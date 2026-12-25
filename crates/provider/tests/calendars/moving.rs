//! An event goes to another calendar, from each of them to each: nothing is ever missing, nothing stays twice, people hear of
//! it once, and what does not come along is said before.

use my_mail_dav::Kind;
use my_mail_model::{
    AccountId, CategoryName, CutPart, EventField, EventWish, Invitations, Kept, MoveCall,
    MoveMails, MoveOutcome, MovePlan, MoveStart, Moved, NewItemKey, OccurrenceKey, Privacy,
    RemoteId, ShowAs, Telling, Told,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};
use serde_json::json;

mod losses;
mod meanwhile;

use crate::world::{BEN, Fake, Mishap, World, at, day, done, hour, key};
use crate::{ben, titled, weekly};

/// An account the event is in, and the one it goes to unless that is the same.
struct Pair {
    here: World,
    there: Option<World>,
    to: RemoteId,
}

/// A second calendar of the user's own.
fn club(world: &World) -> RemoteId {
    let id = match &world.fake {
        Fake::Microsoft(fake) => {
            let mut mailbox = fake.mailbox();
            let calendar = mailbox.calendar();
            calendar.add_calendar("c-club", "Club", "me@example.com", true);
            "c-club"
        }
        Fake::Google(fake) => {
            fake.add_calendar("club@group.calendar.example.com", "Club", &json!({}));
            "club@group.calendar.example.com"
        }
        Fake::Dav(fake) => {
            fake.add_collection(Kind::Calendars, "club", "Club");
            "https://dav.example.org/calendars/ann@example.org/club/"
        }
    };
    id.parse().unwrap()
}

/// Why nothing goes on for a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pause {
    /// A try failed.
    Failure,
    /// A stage is over.
    NextStage,
}

/// Whether the core gives up after this.
fn is_over(error: &CalendarError) -> bool {
    error.refusal().is_some()
        || matches!(
            error.kind(),
            ErrorKind::AccessDenied | ErrorKind::Unsupported | ErrorKind::TooLarge
        )
}

/// A kept text as it comes out of the store.
fn stored(kept: &Kept) -> Kept {
    Kept::new(kept.as_str().to_owned())
}

impl Pair {
    async fn of(from: usize, into: Option<usize>) -> Self {
        let here = World::gated(from).await;
        let there = match into {
            Some(into) => Some(World::gated(into).await),
            None => None,
        };
        let to = club(there.as_ref().unwrap_or(&here));
        Self { here, there, to }
    }

    /// Every way there is: within each account, and from each to each.
    fn ways() -> Vec<(usize, Option<usize>)> {
        let to = [None, Some(0), Some(1), Some(2), Some(3)];
        (0..4)
            .flat_map(|from| to.map(|into| (from, into)))
            .collect()
    }

    fn name(&self) -> String {
        let to = self.there.as_ref().map_or("itself", |there| there.name);
        format!("{} to {to}", self.here.name)
    }

    fn target(&self) -> &World {
        self.there.as_ref().unwrap_or(&self.here)
    }

    /// Whether the server moves it.
    fn is_moved_by_server(&self) -> bool {
        self.there.is_none() && !self.here.is_microsoft()
    }

    fn told(&self) -> usize {
        self.here.told() + self.there.as_ref().map_or(0, World::told)
    }

    fn requests(&self) -> usize {
        self.here.requests() + self.there.as_ref().map_or(0, World::requests)
    }

    async fn start(&self, title: &str) -> Result<MoveStart, CalendarError> {
        let kept = self.here.kept(&self.here.seen(title, None));
        let into = self.there.as_ref().map(|there| &there.client);
        let from = &self.here.calendar;
        let start = self.here.client.plan_move(from, &kept, &self.to, into);
        start.await
    }

    async fn plan(&self, title: &str) -> MovePlan {
        match self.start(title).await {
            Ok(MoveStart::Ready(plan)) => *plan,
            other => panic!("{}: {other:?}", self.name()),
        }
    }

    fn call(&self, title: &str, telling: Telling) -> MoveCall {
        MoveCall {
            from: self.here.calendar.clone(),
            event: self.here.shelf.event(title).event.id.clone(),
            account: self.there.as_ref().map(|_| AccountId::random()),
            to: self.to.clone(),
            key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
            telling,
            called_off: None,
            at: at("2027-03-01T09:00:00Z"),
        }
    }

    /// One try, with the call as it comes out of the store.
    async fn send(
        &self,
        call: &MoveCall,
        kept: &Kept,
        attempt: Attempt,
    ) -> Result<MoveOutcome, CalendarError> {
        let call = MoveCall::from_stored(&call.to_stored().unwrap()).unwrap();
        let into = self.there.as_ref().map(|there| &there.client);
        let sent = self.here.client.move_event(&call, kept, into, attempt);
        sent.await
    }

    /// Stage after stage, as long as nothing fails.
    async fn run(&self, call: &MoveCall, plan: &MovePlan) -> Result<MoveOutcome, CalendarError> {
        let mut kept = plan.kept.clone();
        for _ in 0..6 {
            match self.send(call, &kept, Attempt::First).await? {
                MoveOutcome::GoesOn(next) => kept = stored(&next),
                outcome => return Ok(outcome),
            }
        }
        panic!("{}: it comes to no end", self.name());
    }

    /// Until it is known what became of it. After every failure it is somewhere.
    async fn act(
        &mut self,
        call: &MoveCall,
        plan: &MovePlan,
    ) -> Result<MoveOutcome, CalendarError> {
        self.act_with(call, plan, async |_, _| {}).await
    }

    /// The same, and whatever happens between two tries.
    async fn act_with(
        &mut self,
        call: &MoveCall,
        plan: &MovePlan,
        mut between: impl AsyncFnMut(&mut Self, Pause),
    ) -> Result<MoveOutcome, CalendarError> {
        let (mut kept, mut attempt) = (plan.kept.clone(), Attempt::First);
        for _ in 0..10 {
            let pause = match self.send(call, &kept, attempt).await {
                Ok(MoveOutcome::GoesOn(next)) => {
                    (kept, attempt) = (stored(&next), Attempt::First);
                    Pause::NextStage
                }
                Err(error) if !is_over(&error) => {
                    attempt = Attempt::Again;
                    let (here, there) = self.agendas().await;
                    assert!(
                        !here.is_empty() || !there.is_empty(),
                        "{}: {error}",
                        self.name()
                    );
                    Pause::Failure
                }
                outcome => return outcome,
            };
            between(self, pause).await;
        }
        panic!("{}: it comes to no end", self.name());
    }

    async fn moved(&mut self, title: &str, telling: Telling) -> Moved {
        let plan = self.plan(title).await;
        let call = self.call(title, telling);
        match self.act(&call, &plan).await {
            Ok(MoveOutcome::Done(moved)) => *moved,
            other => panic!("{}: {other:?}", self.name()),
        }
    }

    /// What both calendars show, read from the start; what is stored stays.
    async fn agendas(&mut self) -> (Vec<String>, Vec<String>) {
        self.here.recover();
        if let Some(there) = &self.there {
            there.recover();
        }
        let stored = std::mem::take(&mut self.here.shelf);
        let cursor = self.here.cursor.take();
        let here = self.here.agenda_anew().await;
        let to = self.to.clone();
        let target = self.there.as_mut().unwrap_or(&mut self.here);
        let own = std::mem::replace(&mut target.calendar, to);
        let there = target.agenda_anew().await;
        target.calendar = own;
        (self.here.shelf, self.here.cursor) = (stored, cursor);
        (here, there)
    }

    /// The event as it is in the other calendar.
    async fn there(&mut self, title: &str) -> my_mail_model::EventRecord {
        let to = self.to.clone();
        let target = self.there.as_mut().unwrap_or(&mut self.here);
        let own = std::mem::replace(&mut target.calendar, to);
        target.agenda_anew().await;
        target.calendar = own;
        target.shelf.event(title).event.clone()
    }
}

/// "Stand-up" on six Mondays from 15 March at nine. 22 March is called off, 29 March has another title, 12 April is at eleven.
async fn furnish(world: &mut World, with_ben: bool) {
    let telling = if with_ben {
        Telling::People
    } else {
        Telling::Nobody
    };
    let says = EventWish {
        repeats: Some(Some(weekly())),
        people: with_ben.then(|| vec![ben()]),
        ..titled("Stand-up")
    };
    done(world.create(hour(3, 15, 9), says, telling).await.unwrap());
    world.read().await;
    let at_eleven = EventWish {
        time: Some(hour(4, 12, 11)),
        ..EventWish::default()
    };
    for (on, wish) in [
        (key(3, 29, 9), titled("Long stand-up")),
        (key(4, 12, 9), at_eleven),
    ] {
        let seen = world.seen("Stand-up", Some(on));
        done(world.change(seen, wish, telling).await.unwrap());
    }
    let seen = world.seen("Stand-up", Some(key(3, 22, 9)));
    done(world.delete(seen, telling).await.unwrap());
    world.agenda_anew().await;
}

const SERIES: [&str; 5] = [
    "03-15 09:00 Stand-up",
    "03-29 09:00 Long stand-up",
    "04-05 09:00 Stand-up",
    "04-12 11:00 Stand-up",
    "04-19 09:00 Stand-up",
];
/// The same after what differed was given up.
const PLAIN: [&str; 5] = [
    "03-15 09:00 Stand-up",
    "03-29 09:00 Stand-up",
    "04-05 09:00 Stand-up",
    "04-12 09:00 Stand-up",
    "04-19 09:00 Stand-up",
];

#[tokio::test]
async fn an_event_goes_from_each_to_each_with_what_it_says() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        pair.here.put_review(false);
        pair.here.read().await;
        let before = pair.requests();
        let plan = pair.plan("Design review").await;
        assert!(!plan.has_to_be_asked(), "{name}: {plan:?}");
        assert_eq!(plan.is_made_anew, !pair.is_moved_by_server(), "{name}");
        assert!(pair.requests() > before, "{name}");
        assert_eq!(pair.here.count(), 1, "{name}");
        let moved = pair.moved("Design review", Telling::Nobody).await;
        assert!(moved.is_as_wished, "{name}");
        assert_eq!(
            (&moved.told_here, &moved.told_there, pair.told()),
            (&Told::Nobody, &Told::Nobody, 0),
            "{name}"
        );
        // What is stored of both is right at once.
        pair.here.shelf.apply(&moved.here);
        assert!(!pair.here.shelf.has("Design review"), "{name}");
        let mut there = crate::world::Shelf::default();
        there.apply(&moved.there);
        assert!(there.has("Design review"), "{name}");
        let (here, there) = pair.agendas().await;
        assert_eq!(here, [""; 0], "{name}");
        assert_eq!(there, ["03-16 13:00 Design review"], "{name}");
        let event = pair.there("Design review").await;
        assert_eq!(event.place.as_str(), "Room 4", "{name}");
        let words = event.description.unwrap();
        assert_eq!(words.as_str().trim(), "Bring the drawings", "{name}");
        assert_eq!(event.time, hour(3, 16, 13), "{name}");
    }
}

#[tokio::test]
async fn a_series_goes_with_what_differs_and_what_was_called_off() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        furnish(&mut pair.here, false).await;
        let plan = pair.plan("Stand-up").await;
        assert!(plan.losses.is_empty(), "{name}: {:?}", plan.losses);
        let moved = pair.moved("Stand-up", Telling::Nobody).await;
        assert!(moved.is_as_wished, "{name}");
        let (here, there) = pair.agendas().await;
        assert_eq!(here, [""; 0], "{name}");
        assert_eq!(there, SERIES, "{name}");
        assert_eq!(pair.told(), 0, "{name}");
    }
}

#[tokio::test]
async fn people_are_told_of_a_meeting_made_anew_and_what_differs_is_asked_about() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        furnish(&mut pair.here, true).await;
        let id = pair.here.shelf.event("Stand-up").event.id.clone();
        pair.here.ben_accepts(&id);
        pair.here.agenda_anew().await;
        let plan = pair.plan("Stand-up").await;
        let is_moved = pair.is_moved_by_server();
        assert_eq!(plan.has_to_be_asked(), !is_moved, "{name}");
        assert_eq!(plan.losses.is_empty(), is_moved, "{name}");
        if !is_moved {
            let changed = &plan.losses.event.changed;
            let keys: Vec<OccurrenceKey> = changed.iter().map(|lost| lost.key).collect();
            assert_eq!(keys, [key(3, 29, 9), key(4, 12, 9)], "{name}");
            assert!(changed[0].parts.contains(&CutPart::Title), "{name}");
            let [answer] = plan.losses.event.answers.as_slice() else {
                panic!("{name}: {:?}", plan.losses.event.answers);
            };
            assert_eq!(answer.who.address.as_str(), BEN, "{name}");
        }
        let before = pair.told();
        let moved = pair.moved("Stand-up", Telling::People).await;
        let (here, there) = pair.agendas().await;
        assert_eq!(here, [""; 0], "{name}");
        assert_eq!(there, if is_moved { SERIES } else { PLAIN }, "{name}");
        let event = pair.there("Stand-up").await;
        assert!(event.has_people() && event.is_own, "{name}");
        // Two servers told Ben, each of its own: one that he is invited, the other that the old one is off.
        let by_server = |told: &Told| usize::from(matches!(told, Told::ByServer { .. }));
        let told = by_server(&moved.told_here) + by_server(&moved.told_there);
        assert_eq!(pair.told() - before, told, "{name}: {moved:?}");
        if is_moved {
            assert_eq!(pair.told(), before, "{name}: nobody was asked");
        } else {
            assert_ne!(moved.told_here, Told::Nobody, "{name}");
            assert_ne!(moved.told_there, Told::Nobody, "{name}");
        }
    }
}

/// The invitation goes by what holds for one account, the cancellation by what holds for the other.
#[tokio::test]
async fn each_server_tells_what_its_own_account_wants() {
    for (from, into) in Pair::ways() {
        if into.is_none() {
            continue;
        }
        for invites in [true, false] {
            let mut pair = Pair::of(from, into).await;
            let name = pair.name();
            pair.here.put_review(true);
            pair.here.read().await;
            let plan = pair.plan("Design review").await;
            let of = |is_told| {
                if is_told {
                    Telling::People
                } else {
                    Telling::Nobody
                }
            };
            let call = MoveCall {
                called_off: Some(of(!invites)),
                ..pair.call("Design review", of(invites))
            };
            let silent = if invites { &pair.here } else { pair.target() };
            let can = silent.client.abilities().await.unwrap();
            let before = pair.told();
            let ended = pair.run(&call, &plan).await;
            if can.invitations == Invitations::ByServer && !can.telling_is_a_choice {
                // This one always writes to people: that is said before anything is done.
                let error = ended.unwrap_err();
                let is_asked = matches!(error.refusal(), Some(Refusal::WouldTell));
                assert!(is_asked, "{name}: {error:?}");
                assert_eq!(pair.told(), before, "{name}");
                continue;
            }
            let Ok(MoveOutcome::Done(moved)) = ended else {
                panic!("{name}: {ended:?}");
            };
            let (heard, silent) = if invites {
                (&moved.told_there, &moved.told_here)
            } else {
                (&moved.told_here, &moved.told_there)
            };
            assert_eq!(*silent, Told::Nobody, "{name}");
            assert_ne!(*heard, Told::Nobody, "{name}");
            let by_server = usize::from(matches!(heard, Told::ByServer { .. }));
            assert_eq!(pair.told() - before, by_server, "{name}");
        }
    }
}

/// Also when nothing is lost: nobody answered yet, and it takes place once.
#[tokio::test]
async fn how_many_people_get_mails_is_said_before() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        pair.here.put_review(true);
        pair.here.read().await;
        let plan = pair.plan("Design review").await;
        assert!(plan.losses.is_empty(), "{name}: {:?}", plan.losses);
        let is_moved = pair.is_moved_by_server();
        let two = usize::from(!is_moved);
        let mails = MoveMails {
            two,
            only_cancelled: 0,
        };
        assert_eq!(plan.mails, mails, "{name}");
        assert_eq!(plan.has_to_be_asked(), !is_moved, "{name}");
    }
}

/// Ben is in one of six meetings alone: that one is called off for him, and he is not invited anew.
#[tokio::test]
async fn whoever_is_in_a_single_meeting_only_gets_the_cancellation() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        furnish(&mut pair.here, false).await;
        let seen = pair.here.seen("Stand-up", Some(key(4, 5, 9)));
        let wish = EventWish {
            people: Some(vec![ben()]),
            ..EventWish::default()
        };
        let changed = pair.here.change(seen, wish, Telling::People).await;
        done(changed.unwrap());
        pair.here.agenda_anew().await;
        let plan = pair.plan("Stand-up").await;
        let mails = MoveMails {
            two: 0,
            only_cancelled: usize::from(!pair.is_moved_by_server()),
        };
        assert_eq!(plan.mails, mails, "{name}");
    }
}

#[tokio::test]
async fn nobody_hears_of_a_move_unasked() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        pair.here.put_review(true);
        pair.here.read().await;
        let plan = pair.plan("Design review").await;
        let call = pair.call("Design review", Telling::Nobody);
        let (before, written) = (pair.told(), pair.target().writes());
        let outcome = pair.act(&call, &plan).await;
        assert_eq!(pair.told(), before, "{name}");
        let (here, there) = pair.agendas().await;
        assert_eq!(here.len() + there.len(), 1, "{name}");
        let would_tell = [from, into.unwrap_or(from)]
            .iter()
            .any(|which| [0, 2].contains(which));
        if would_tell && !pair.is_moved_by_server() {
            let refusal = outcome.unwrap_err().refusal();
            assert_eq!(refusal, Some(Refusal::WouldTell), "{name}");
            assert_eq!(
                pair.target().writes(),
                written,
                "{name}: made and taken back"
            );
            assert_eq!(here.len(), 1, "{name}");
        } else {
            assert!(
                matches!(outcome, Ok(MoveOutcome::Done(_))),
                "{name}: {outcome:?}"
            );
        }
    }
}

/// Whichever request of a move fails, before it is done or after.
async fn whichever_call_fails(from: usize, into: Option<usize>, with_ben: bool) {
    let mut pair = Pair::of(from, into).await;
    furnish(&mut pair.here, with_ben).await;
    let plan = pair.plan("Stand-up").await;
    let requests = |pair: &Pair| {
        let there = pair.there.as_ref().map_or(0, World::requests);
        [pair.here.requests(), there]
    };
    let telling = if with_ben {
        Telling::People
    } else {
        Telling::Nobody
    };
    let (before, told) = (requests(&pair), pair.told());
    let call = pair.call("Stand-up", telling);
    let outcome = pair.act(&call, &plan).await.unwrap();
    assert!(matches!(outcome, MoveOutcome::Done(_)), "{outcome:?}");
    let after = requests(&pair);
    let told = pair.told() - told;
    for side in [0, 1] {
        for request in 0..after[side] - before[side] {
            for mishap in [Mishap::Refused, Mishap::LostAnswer] {
                let mut pair = Pair::of(from, into).await;
                furnish(&mut pair.here, with_ben).await;
                let plan = pair.plan("Stand-up").await;
                let call = pair.call("Stand-up", telling);
                let before = pair.told();
                let failing = if side == 0 { &pair.here } else { pair.target() };
                failing.fail_after(request, mishap);
                let what = format!("{}, {mishap:?} at {request} of side {side}", pair.name());
                let outcome = pair.act(&call, &plan).await;
                assert!(
                    matches!(outcome, Ok(MoveOutcome::Done(_))),
                    "{what}: {outcome:?}"
                );
                let (here, there) = pair.agendas().await;
                assert_eq!(here, [""; 0], "{what}");
                let expected = if with_ben && !pair.is_moved_by_server() {
                    PLAIN
                } else {
                    SERIES
                };
                assert_eq!(there, expected, "{what}");
                // Google's fake counts requests and not mails: one that was lost is asked again.
                if from != 1 && into != Some(1) {
                    assert_eq!(pair.told() - before, told, "{what}");
                }
            }
        }
    }
}

/// With people to each calendar; without them, when what differs comes along, within the account and to the next one.
async fn whichever_call_fails_from(from: usize, into: Option<usize>) {
    whichever_call_fails(from, into, true).await;
    if into.is_none_or(|into| into == (from + 1) % 4) {
        whichever_call_fails(from, into, false).await;
    }
}

macro_rules! failing {
    ($($name:ident: $into:expr;)*) => {$(
        mod $name {
            use super::whichever_call_fails_from;

            #[tokio::test]
            async fn from_microsoft_whichever_call_fails() {
                whichever_call_fails_from(0, $into).await;
            }

            #[tokio::test]
            async fn from_google_whichever_call_fails() {
                whichever_call_fails_from(1, $into).await;
            }

            #[tokio::test]
            async fn from_a_scheduling_server_whichever_call_fails() {
                whichever_call_fails_from(2, $into).await;
            }

            #[tokio::test]
            async fn from_a_plain_server_whichever_call_fails() {
                whichever_call_fails_from(3, $into).await;
            }
        }
    )*};
}

failing! {
    nothing_is_lost_within_the_account: None;
    nothing_is_lost_to_microsoft: Some(0);
    nothing_is_lost_to_google: Some(1);
    nothing_is_lost_to_a_scheduling_server: Some(2);
    nothing_is_lost_to_a_plain_server: Some(3);
}

/// Somebody changes or deletes the event before any one request to where it is.
#[tokio::test]
async fn what_somebody_does_meanwhile_is_not_lost() {
    for from in [0, 1] {
        for into in [None, Some(1 - from), Some(3)] {
            for deletes in [false, true] {
                for step in 0..60 {
                    let mut pair = Pair::of(from, into).await;
                    let id = pair.here.put_review(false);
                    pair.here.read().await;
                    let plan = pair.plan("Design review").await;
                    let call = pair.call("Design review", Telling::Nobody);
                    let what = format!("{} at {step}, deletes: {deletes}", pair.name());
                    let mut has_acted = false;
                    let was_there = |world: &World| world.count() == 1;
                    let sent = pair.run(&call, &plan);
                    let outcome = pair
                        .here
                        .among(sent, async |world, at| {
                            if at == step && was_there(world) {
                                has_acted = true;
                                if deletes {
                                    world.delete_elsewhere(&id).await;
                                } else {
                                    world.rename_elsewhere(&id, "Review");
                                }
                            }
                        })
                        .await;
                    let (here, there) = pair.agendas().await;
                    if !has_acted {
                        assert!(matches!(outcome, Ok(MoveOutcome::Done(_))), "{what}");
                        assert_eq!((here.len(), there.len()), (0, 1), "{what}");
                        break;
                    }
                    match outcome.unwrap_or_else(|error| panic!("{what}: {error}")) {
                        MoveOutcome::ChangedElsewhere(_) => {
                            assert_eq!(here, ["03-16 13:00 Review"], "{what}");
                            assert_eq!(there, [""; 0], "{what}");
                        }
                        MoveOutcome::Gone => {
                            assert!(deletes, "{what}");
                            assert_eq!((here.len(), there.len()), (0, 0), "{what}");
                        }
                        // It was done in the instant after the last look.
                        MoveOutcome::Done(_) => {
                            assert_eq!((here.len(), there.len()), (0, 1), "{what}");
                        }
                        MoveOutcome::WouldComeBack(_) | MoveOutcome::GoesOn(_) => panic!("{what}"),
                    }
                }
            }
        }
    }
}

/// The user agreed to the event as it was then.
#[tokio::test]
async fn an_event_that_changed_since_is_asked_about_anew() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        let id = pair.here.put_review(false);
        pair.here.read().await;
        let plan = pair.plan("Design review").await;
        let call = pair.call("Design review", Telling::Nobody);
        pair.here.rename_elsewhere(&id, "Review");
        let start = pair.start("Design review").await;
        assert!(
            matches!(start, Ok(MoveStart::ChangedElsewhere(_))),
            "{name}: {start:?}"
        );
        let outcome = pair.act(&call, &plan).await;
        assert!(
            matches!(outcome, Ok(MoveOutcome::ChangedElsewhere(_))),
            "{name}: {outcome:?}"
        );
        let (here, there) = pair.agendas().await;
        assert_eq!((here.len(), there.len()), (1, 0), "{name}");
        pair.here.delete_elsewhere(&id).await;
        let start = pair.start("Design review").await;
        assert!(matches!(start, Ok(MoveStart::Gone)), "{name}: {start:?}");
        let outcome = pair.act(&call, &plan).await;
        assert!(
            matches!(outcome, Ok(MoveOutcome::Gone)),
            "{name}: {outcome:?}"
        );
        assert_eq!(pair.agendas().await.1, [""; 0], "{name}");
    }
}

#[tokio::test]
async fn what_the_other_calendar_has_no_word_for_is_named() {
    for from in [0, 2] {
        let mut pair = Pair::of(from, Some(1)).await;
        let name = pair.name();
        let says = EventWish {
            categories: Some(vec![CategoryName::new("Club").unwrap()]),
            show_as: Some(ShowAs::Away),
            privacy: Some(Privacy::Private),
            reminder: Some(Some(45)),
            ..titled("Regatta")
        };
        let made = pair.here.create(hour(3, 19, 12), says, Telling::Nobody);
        done(made.await.unwrap());
        pair.here.read().await;
        let plan = pair.plan("Regatta").await;
        let mut fields = plan.losses.fields.clone();
        fields.sort_by_key(|field| format!("{field:?}"));
        assert_eq!(
            fields,
            [EventField::Categories, EventField::ShowAs],
            "{name}"
        );
        assert!(
            plan.losses.event.is_empty(),
            "{name}: {:?}",
            plan.losses.event
        );
        assert!(
            pair.moved("Regatta", Telling::Nobody).await.is_as_wished,
            "{name}"
        );
        let event = pair.there("Regatta").await;
        assert_eq!(event.privacy, Privacy::Private, "{name}");
        assert_eq!(event.reminders.shown(&[]), Some(45), "{name}");
    }
}

#[tokio::test]
async fn what_is_not_the_users_is_not_moved() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        pair.here.put_invitation();
        pair.here.read().await;
        let before = pair.told();
        let start = pair.start("Planning").await;
        if from >= 2 && into.is_none() {
            // The file is the user's own, whoever holds the meeting.
            let moved = pair.moved("Planning", Telling::Nobody).await;
            assert_eq!(moved.told_there, Told::Nobody, "{name}");
        } else {
            let refusal = start.unwrap_err().refusal();
            assert_eq!(refusal, Some(Refusal::NotYours), "{name}");
        }
        assert_eq!(pair.told(), before, "{name}");
    }
}

#[tokio::test]
async fn what_makes_no_sense_is_refused() {
    let mut pair = Pair::of(0, Some(1)).await;
    furnish(&mut pair.here, false).await;
    let plan = pair.plan("Stand-up").await;
    let mut call = pair.call("Stand-up", Telling::Nobody);
    call.account = None;
    let refusal = |outcome: Result<MoveOutcome, CalendarError>| outcome.unwrap_err().refusal();
    let sent = pair.send(&call, &plan.kept, Attempt::First).await;
    assert!(matches!(refusal(sent), Some(Refusal::Invalid(_))));
    // Another calendar, and another event, than was agreed to.
    let mut other = pair.call("Stand-up", Telling::Nobody);
    other.to = "elsewhere@example.com".parse().unwrap();
    let sent = pair.send(&other, &plan.kept, Attempt::First).await;
    assert_eq!(refusal(sent), Some(Refusal::Kept));
    let mut other = pair.call("Stand-up", Telling::Nobody);
    other.event = "FAKE-99".parse().unwrap();
    let sent = pair.send(&other, &plan.kept, Attempt::First).await;
    assert_eq!(refusal(sent), Some(Refusal::Kept));
    let kept = pair.here.kept(&pair.here.seen("Stand-up", None));
    let from = pair.here.calendar.clone();
    let start = pair.here.client.plan_move(&from, &kept, &from, None).await;
    assert!(matches!(
        start.unwrap_err().refusal(),
        Some(Refusal::Invalid(_))
    ));
    // One occurrence by itself.
    let seen = pair.here.seen_apart("Long stand-up", None);
    let kept = pair.here.kept(&seen);
    let into = pair.there.as_ref().map(|there| &there.client);
    let start = pair.here.client.plan_move(&from, &kept, &pair.to, into);
    assert!(matches!(
        start.await.unwrap_err().refusal(),
        Some(Refusal::Invalid(_))
    ));
    assert_eq!(
        pair.agendas().await,
        (SERIES.map(str::to_owned).to_vec(), Vec::new())
    );
}

#[tokio::test]
async fn a_calendar_that_may_not_be_written_to_gets_nothing() {
    let mut pair = Pair::of(0, Some(2)).await;
    pair.here.put_review(false);
    pair.here.read().await;
    let plan = pair.plan("Design review").await;
    if let Fake::Dav(fake) = &pair.target().fake {
        fake.set_privileges("club", &["read"]);
        fake.fail("PUT", "club", my_mail_dav::fake::Fault::status(403), 9);
    }
    let start = pair.start("Design review").await;
    assert_eq!(start.unwrap_err().refusal(), Some(Refusal::NotYours));
    let call = pair.call("Design review", Telling::Nobody);
    let error = pair.act(&call, &plan).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let (here, there) = pair.agendas().await;
    assert_eq!((here.len(), there.len()), (1, 0));
}

/// It is made there, and may not be deleted here: what was made goes again, and whoever was invited hears of it.
#[tokio::test]
async fn what_cannot_be_deleted_here_is_not_left_there() {
    let mut pair = Pair::of(0, Some(2)).await;
    pair.here.put_review(true);
    pair.here.read().await;
    let plan = pair.plan("Design review").await;
    let call = pair.call("Design review", Telling::People);
    if let Fake::Microsoft(fake) = &pair.here.fake {
        let trouble = crate::graph::Trouble::Refused(403, "ErrorAccessDenied");
        fake.mailbox().write_fails("/events", 9, trouble);
    }
    let error = pair.act(&call, &plan).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let (here, there) = pair.agendas().await;
    assert_eq!((here.len(), there.len()), (1, 0));
    // The invitation, and that it is off.
    assert_eq!(pair.target().told(), 2);
}

/// Exchange will not leave out a day that was called off.
#[tokio::test]
async fn what_would_come_back_is_not_moved() {
    let mut pair = Pair::of(1, Some(0)).await;
    furnish(&mut pair.here, true).await;
    let plan = pair.plan("Stand-up").await;
    let call = pair.call("Stand-up", Telling::People);
    if let Fake::Microsoft(fake) = &pair.target().fake {
        let trouble = crate::graph::Trouble::Refused(403, "ErrorAccessDenied");
        fake.mailbox().write_fails("_2027-03-22", 9, trouble);
    }
    let outcome = pair.act(&call, &plan).await;
    assert!(
        matches!(&outcome, Err(error) if error.kind() == ErrorKind::AccessDenied),
        "{outcome:?}"
    );
    let (here, there) = pair.agendas().await;
    assert_eq!((here.len(), there.len()), (5, 0));
    assert_eq!(pair.target().told(), 0);
}

/// Whole days stay whole days, and a day is what an occurrence is called by.
#[tokio::test]
async fn a_series_of_whole_days_goes_as_one() {
    for (from, into) in Pair::ways() {
        let mut pair = Pair::of(from, into).await;
        let name = pair.name();
        let time = my_mail_model::EventTime::AllDay {
            first: day(3, 15),
            until: day(3, 16),
        };
        let says = EventWish {
            repeats: Some(Some(weekly())),
            ..titled("Bins")
        };
        done(pair.here.create(time, says, Telling::Nobody).await.unwrap());
        pair.here.read().await;
        let off = OccurrenceKey::Day(day(3, 22));
        let seen = pair.here.seen("Bins", Some(off));
        done(pair.here.delete(seen, Telling::Nobody).await.unwrap());
        let before = pair.here.agenda_anew().await;
        assert_eq!(before.len(), 5, "{name}");
        pair.moved("Bins", Telling::Nobody).await;
        let (here, there) = pair.agendas().await;
        assert_eq!((here, there), (Vec::new(), before), "{name}");
    }
}

/// An account is to be silent for good, and the user said yes to a server that can't keep quiet: it writes, and every other one stays silent.
#[tokio::test]
async fn a_yes_to_a_server_that_cannot_keep_quiet_is_none_to_any_other() {
    for (from, into) in Pair::ways() {
        if into.is_none() {
            continue;
        }
        for is_here in [true, false] {
            let mut pair = Pair::of(from, into).await;
            let name = pair.name();
            pair.here.put_review(true);
            pair.here.read().await;
            let plan = pair.plan("Design review").await;
            let (there, here) = if is_here {
                (Telling::People, Telling::ByServerOnly)
            } else {
                (Telling::ByServerOnly, Telling::People)
            };
            let call = MoveCall {
                called_off: Some(here),
                ..pair.call("Design review", there)
            };
            let silent = if is_here { &pair.here } else { pair.target() };
            let can = silent.client.abilities().await.unwrap();
            let always_tells = can.invitations == Invitations::ByServer && !can.telling_is_a_choice;
            let before = pair.told();
            let ended = pair.run(&call, &plan).await;
            let Ok(MoveOutcome::Done(moved)) = ended else {
                panic!("{name}: {ended:?}");
            };
            let (silent, heard) = if is_here {
                (&moved.told_here, &moved.told_there)
            } else {
                (&moved.told_there, &moved.told_here)
            };
            assert_ne!(*heard, Told::Nobody, "{name}");
            let by_server = |told: &Told| matches!(told, Told::ByServer { .. });
            assert_eq!(by_server(silent), always_tells, "{name}: {silent:?}");
            assert_eq!(*silent == Told::Nobody, !always_tells, "{name}");
            let mails = [silent, heard].into_iter().filter(|told| by_server(told));
            assert_eq!(pair.told() - before, mails.count(), "{name}");
        }
    }
}
