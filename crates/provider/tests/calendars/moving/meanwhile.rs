//! What others do while an event is on its way, and what is refused in the middle of it: what somebody did counts, nobody is
//! invited to what is gone, and nothing stays twice.

use my_mail_dav::fake::Fault;
use my_mail_model::{MoveOutcome, Telling};
use my_mail_provider::ErrorKind;
use serde_json::json;

use super::{
    Attempt, CalendarError, Kept, MoveCall, Pair, Pause, SERIES, furnish, is_over, stored,
};
use crate::titled;
use crate::world::{BERLIN, Fake, Mishap, World, done, key};

/// How many requests a move takes, to where the event is and to where it goes.
async fn requests_of(from: usize, into: Option<usize>, scene: Scene) -> [usize; 2] {
    let mut pair = Pair::of(from, into).await;
    let (title, telling) = scene.set(&mut pair).await;
    let plan = pair.plan(title).await;
    let requests = |pair: &Pair| {
        let there = pair.there.as_ref().map_or(0, World::requests);
        [pair.here.requests(), there]
    };
    let before = requests(&pair);
    let outcome = pair.run(&pair.call(title, telling), &plan).await;
    assert!(matches!(outcome, Ok(MoveOutcome::Done(_))), "{outcome:?}");
    let after = requests(&pair);
    [after[0] - before[0], after[1] - before[1]]
}

/// What is moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    WithBen,
    Series,
}

impl Scene {
    async fn set(self, pair: &mut Pair) -> (&'static str, Telling) {
        match self {
            Self::Series => {
                furnish(&mut pair.here, false).await;
                ("Stand-up", Telling::Nobody)
            }
            Self::WithBen => {
                pair.here.put_review(true);
                pair.here.read().await;
                ("Design review", Telling::People)
            }
        }
    }

    /// How many lines the agenda shows of it.
    const fn lines(self) -> usize {
        match self {
            Self::Series => SERIES.len(),
            Self::WithBen => 1,
        }
    }
}

/// A try breaks off at any request, and before the next one somebody deletes or changes the event. What they changed counts. After they
/// deleted it, what was made already is the last there is, and stays; nothing is made any more, and nobody is invited.
async fn what_happens_after_a_failure_counts(from: usize, into: usize, scene: Scene) {
    let requests = requests_of(from, Some(into), scene).await;
    for (side, count) in requests.into_iter().enumerate() {
        for request in 0..count {
            for mishap in [Mishap::Refused, Mishap::LostAnswer] {
                for deletes in [true, false] {
                    let what = format!(
                        "{from} to {into}, {scene:?}: {mishap:?} at {request} of side {side}, deletes: {deletes}"
                    );
                    let failure = (side, request, mishap);
                    interrupted(from, into, scene, failure, deletes, &what).await;
                }
            }
        }
    }
}

async fn interrupted(
    from: usize,
    into: usize,
    scene: Scene,
    (side, request, mishap): (usize, usize, Mishap),
    deletes: bool,
    what: &str,
) {
    let mut pair = Pair::of(from, Some(into)).await;
    let (title, telling) = scene.set(&mut pair).await;
    let plan = pair.plan(title).await;
    let call = pair.call(title, telling);
    let failing = if side == 0 { &pair.here } else { pair.target() };
    failing.cut_after(request, mishap);
    let mut has_failed = false;
    // How many had heard of the new one when somebody acted, and whether it was there already.
    let mut acted = None;
    let outcome = pair
        .act_with(&call, &plan, async |pair, pause| {
            has_failed |= pause == Pause::Failure;
            if pause == Pause::Failure && acted.is_none() && pair.here.count() == 1 {
                acted = Some((pair.target().told(), !pair.agendas().await.1.is_empty()));
                if deletes {
                    pair.here.delete_elsewhere(&call.event).await;
                } else {
                    pair.here.rename_elsewhere(&call.event, "Review");
                }
            }
        })
        .await;
    let outcome = outcome.unwrap_or_else(|error| panic!("{what}: {error}"));
    assert!(has_failed, "{what}: nobody noticed");
    let (here, there) = pair.agendas().await;
    let sizes = (here.len(), there.len());
    let Some((invited, was_made)) = acted else {
        assert!(
            matches!(outcome, MoveOutcome::Done(_)),
            "{what}: {outcome:?}"
        );
        assert_eq!(sizes, (0, scene.lines()), "{what}");
        return;
    };
    match outcome {
        MoveOutcome::Gone => {
            assert!(deletes && !was_made, "{what}");
            assert_eq!(sizes, (0, 0), "{what}");
        }
        MoveOutcome::ChangedElsewhere(_) => {
            assert!(!deletes, "{what}");
            assert_eq!(sizes, (scene.lines(), 0), "{what}");
            assert!(here.iter().any(|line| line.ends_with("Review")), "{what}");
        }
        // Whose deletion it was nobody can tell, and the new one is the last there is.
        MoveOutcome::Done(moved) => {
            assert!(deletes && was_made, "{what}");
            assert_eq!(sizes.0, 0, "{what}");
            assert!(sizes.1 > 0, "{what}");
            if moved.is_as_wished {
                assert_eq!(sizes.1, scene.lines(), "{what}");
            }
        }
        other => panic!("{what}: {other:?}"),
    }
    if invited == 0 {
        assert_eq!(pair.target().told(), 0, "{what}: invited to what is gone");
    }
}

macro_rules! interrupted {
    ($($name:ident: $from:expr;)*) => {$(
        #[tokio::test]
        async fn $name() {
            for into in 0..4 {
                what_happens_after_a_failure_counts($from, into, Scene::WithBen).await;
            }
            what_happens_after_a_failure_counts($from, ($from + 1) % 4, Scene::Series).await;
        }
    )*};
}

interrupted! {
    nothing_comes_back_from_microsoft_after_a_failure: 0;
    nothing_comes_back_from_google_after_a_failure: 1;
    nothing_comes_back_from_a_scheduling_server_after_a_failure: 2;
    nothing_comes_back_from_a_plain_server_after_a_failure: 3;
}

/// Between two stages the computer can be off for a week. What somebody did in it counts, also in single meetings of a series,
/// which its own version does not show at Microsoft and Google.
#[tokio::test]
async fn what_happens_between_the_stages_counts() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Act {
        Delete,
        Rename,
        RenameOne,
        CallOffOne,
        /// Of the new one.
        DeleteThere,
    }
    let acts = [
        Act::Delete,
        Act::Rename,
        Act::RenameOne,
        Act::CallOffOne,
        Act::DeleteThere,
    ];
    for from in 0..4 {
        let into = (from + 1) % 4;
        for act in acts {
            for stage in 0..2 {
                let mut pair = Pair::of(from, Some(into)).await;
                let what = format!("{}: {act:?} after {stage}", pair.name());
                furnish(&mut pair.here, false).await;
                let plan = pair.plan("Stand-up").await;
                let call = pair.call("Stand-up", Telling::Nobody);
                let mut pauses = 0;
                let outcome = pair.act_with(&call, &plan, async |pair, _| {
                    pauses += 1;
                    if pauses != stage + 1 {
                        return;
                    }
                    let one = pair.here.seen("Stand-up", Some(key(4, 5, 9)));
                    let nobody = Telling::Nobody;
                    match act {
                        Act::Delete => pair.here.delete_elsewhere(&call.event).await,
                        Act::Rename => pair.here.rename_elsewhere(&call.event, "Daily"),
                        Act::RenameOne => {
                            let changed = pair.here.change(one, titled("Party"), nobody).await;
                            done(changed.unwrap());
                        }
                        Act::CallOffOne => {
                            done(pair.here.delete(one, nobody).await.unwrap());
                        }
                        Act::DeleteThere => {
                            let to = pair.to.clone();
                            let there = pair.there.as_mut().unwrap();
                            let own = std::mem::replace(&mut there.calendar, to);
                            there.agenda_anew().await;
                            let new = there.seen("Stand-up", None);
                            done(there.delete(new, nobody).await.unwrap());
                            there.calendar = own;
                        }
                    }
                });
                let outcome = outcome.await.unwrap();
                assert!(pauses > stage, "{what}");
                let (here, there) = pair.agendas().await;
                if act == Act::Delete {
                    // What was made is the last there is.
                    assert!(
                        matches!(outcome, MoveOutcome::Done(_)),
                        "{what}: {outcome:?}"
                    );
                    assert_eq!(here, [""; 0], "{what}");
                    assert_eq!(there, SERIES, "{what}");
                } else {
                    assert!(
                        matches!(outcome, MoveOutcome::ChangedElsewhere(_)),
                        "{what}: {outcome:?}"
                    );
                    assert_eq!(there, [""; 0], "{what}");
                    let left = SERIES.len() - usize::from(act == Act::CallOffOne);
                    assert_eq!(here.len(), left, "{what}");
                }
            }
        }
    }
}

/// Whichever request is refused for good, it is over, and the event is in one of the two.
async fn whichever_is_refused(from: usize, into: Option<usize>, scene: Scene) {
    let requests = requests_of(from, into, scene).await;
    for (side, count) in requests.into_iter().enumerate() {
        for request in 0..count {
            let mut pair = Pair::of(from, into).await;
            let (title, telling) = scene.set(&mut pair).await;
            let plan = pair.plan(title).await;
            let call = pair.call(title, telling);
            let failing = if side == 0 { &pair.here } else { pair.target() };
            failing.fail_after(request, Mishap::Denied);
            let what = format!("{}, {scene:?} at {request} of side {side}", pair.name());
            let outcome = pair.act(&call, &plan).await;
            let (here, there) = pair.agendas().await;
            let sizes = (here.len(), there.len());
            match outcome {
                Ok(MoveOutcome::Done(_)) => assert_eq!(sizes, (0, scene.lines()), "{what}"),
                Err(error) if is_over(&error) => {
                    assert_eq!(sizes, (scene.lines(), 0), "{what}: {error}");
                }
                other => panic!("{what}: {other:?}"),
            }
        }
    }
}

#[tokio::test]
async fn a_refusal_for_good_leaves_nothing_twice() {
    for from in 0..4 {
        for into in [Some(0), Some(1), Some(2), Some(3)] {
            whichever_is_refused(from, into, Scene::WithBen).await;
        }
    }
}

#[tokio::test]
async fn a_refusal_for_good_leaves_nothing_of_a_series_twice() {
    for from in 0..4 {
        for into in [None, Some((from + 1) % 4)] {
            whichever_is_refused(from, into, Scene::Series).await;
        }
    }
}

/// A try breaks off anywhere, and the next may not even read the event: it is not over with two, nor with none.
#[tokio::test]
async fn a_refusal_after_a_failure_leaves_nothing_twice() {
    for from in 0..4 {
        for into in 0..4 {
            let scene = Scene::WithBen;
            let [here, there] = requests_of(from, Some(into), scene).await;
            let here = (0..here).map(|request| (0, request));
            for (side, request) in here.chain((0..there).map(|request| (1, request))) {
                let mut pair = Pair::of(from, Some(into)).await;
                let (title, telling) = scene.set(&mut pair).await;
                let plan = pair.plan(title).await;
                let call = pair.call(title, telling);
                let what = format!("{} at {request} of side {side}", pair.name());
                let failing = if side == 0 { &pair.here } else { pair.target() };
                failing.fail_after(request, Mishap::LostAnswer);
                let mut is_denied = false;
                let outcome = pair.act_with(&call, &plan, async |pair, pause| {
                    if pause == Pause::Failure && !is_denied {
                        is_denied = true;
                        pair.here.fail_after(0, Mishap::Denied);
                    }
                });
                let error = outcome.await;
                let (here, there) = pair.agendas().await;
                let sizes = (here.len(), there.len());
                match error {
                    Ok(MoveOutcome::Done(_)) => assert_eq!(sizes, (0, 1), "{what}"),
                    Err(error) if is_over(&error) => assert_eq!(sizes, (1, 0), "{what}: {error}"),
                    other => panic!("{what}: {other:?}"),
                }
            }
        }
    }
}

/// It may not be deleted here, and what was made there not be taken back at once: only when that is done it is over.
#[tokio::test]
async fn what_cannot_be_taken_back_yet_is_not_over() {
    let mut pair = Pair::of(2, Some(0)).await;
    let (title, telling) = Scene::WithBen.set(&mut pair).await;
    let plan = pair.plan(title).await;
    let call = pair.call(title, telling);
    let (mut stages, mut failures) = (0, 0);
    let outcome = pair.act_with(&call, &plan, async |pair, pause| {
        match pause {
            Pause::NextStage => stages += 1,
            Pause::Failure => failures += 1,
        }
        if stages < 2 {
            return;
        }
        if let Fake::Dav(fake) = &pair.here.fake {
            fake.fail("DELETE", "work", Fault::status(403), 9);
        }
        if failures == 0
            && let Fake::Microsoft(fake) = &pair.target().fake
        {
            let trouble = crate::graph::Trouble::Refused(403, "ErrorAccessDenied");
            fake.mailbox().write_fails("/events", 1, trouble);
        }
    });
    let error = outcome.await.unwrap_err();
    assert_eq!((stages, failures), (2, 1));
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let (here, there) = pair.agendas().await;
    assert_eq!((here.len(), there.len()), (1, 0));
}

/// The invitations are refused, for any reason a server has, and with `with_deletion` taking back what was made is refused too. Returns what the
/// first try came to.
async fn refused_invitation(
    pair: &Pair,
    call: &MoveCall,
    plan: &my_mail_model::MovePlan,
    (status, code): (u16, &'static str),
    with_deletion: bool,
) -> Result<MoveOutcome, CalendarError> {
    let mut is_planted = false;
    let sent = pair.run(call, plan);
    let outcome = pair.target().among(sent, async |world, _| {
        let Fake::Microsoft(fake) = &world.fake else {
            unreachable!()
        };
        // It is there, and nobody is invited yet.
        if is_planted || fake.mailbox().calendar().subjects("c-club").is_empty() {
            return;
        }
        is_planted = true;
        let trouble = crate::graph::Trouble::Refused(status, code);
        let times = if with_deletion { 2 } else { 1 };
        fake.mailbox().write_fails("/events", times, trouble);
    });
    let outcome = outcome.await;
    assert!(is_planted);
    outcome
}

/// However the server says that it won't invite people, what was made goes again before that is told.
#[tokio::test]
async fn an_invitation_that_is_refused_leaves_no_second_event() {
    for from in 0..4 {
        for reason in [
            (400, "ErrorInvalidRecipients"),
            (404, "ErrorItemNotFound"),
            (403, "ErrorAccessDenied"),
        ] {
            let mut pair = Pair::of(from, Some(0)).await;
            let (title, telling) = Scene::WithBen.set(&mut pair).await;
            let plan = pair.plan(title).await;
            let call = pair.call(title, telling);
            let what = format!("{}, {reason:?}", pair.name());
            let first = refused_invitation(&pair, &call, &plan, reason, false).await;
            let outcome = match first {
                // It was not there for a moment: it is looked at again.
                Err(error) if !is_over(&error) => {
                    let text = (&plan.kept, Attempt::Again);
                    go_on(&mut pair, &call, text, true, &what).await.0
                }
                outcome => outcome,
            };
            let (here, there) = pair.agendas().await;
            let sizes = (here.len(), there.len());
            match outcome {
                Ok(MoveOutcome::Done(_)) => {
                    assert_eq!((reason.0, sizes), (404, (0, 1)), "{what}");
                }
                Err(error) => {
                    assert!(is_over(&error), "{what}: {error}");
                    assert_eq!(sizes, (1, 0), "{what}: {error}");
                    if reason.0 == 400 {
                        assert_eq!(error.kind(), ErrorKind::InvalidRecipients);
                    }
                }
                other => panic!("{what}: {other:?}"),
            }
        }
    }
}

/// It can't be taken back either: both are there, so that is no plain refusal, and the next try goes on with the one that was made.
#[tokio::test]
async fn what_was_refused_and_not_taken_back_is_in_doubt() {
    for from in 0..4 {
        let mut pair = Pair::of(from, Some(0)).await;
        let (title, telling) = Scene::WithBen.set(&mut pair).await;
        let plan = pair.plan(title).await;
        let call = pair.call(title, telling);
        let reason = (400, "ErrorInvalidRecipients");
        let first = refused_invitation(&pair, &call, &plan, reason, true).await;
        let name = pair.name();
        assert!(
            matches!(first, Err(CalendarError::NotSeen)),
            "{name}: {first:?}"
        );
        let (here, there) = pair.agendas().await;
        assert_eq!((here.len(), there.len()), (1, 1), "{name}");
        let text = (&plan.kept, Attempt::Again);
        let (outcome, _) = go_on(&mut pair, &call, text, true, &name).await;
        assert!(
            matches!(outcome, Ok(MoveOutcome::Done(_))),
            "{name}: {outcome:?}"
        );
        let (here, there) = pair.agendas().await;
        assert_eq!((here.len(), there.len()), (0, 1), "{name}");
    }
}

/// Renames the new one, or deletes it, as somebody does on another device. Nobody hears of that.
async fn act_there(pair: &mut Pair, title: &str, new_title: Option<&str>) {
    let to = pair.to.clone();
    let world = pair.there.as_mut().unwrap();
    let own = std::mem::replace(&mut world.calendar, to);
    world.agenda_anew().await;
    let new = world.seen(title, None);
    let outcome = match new_title {
        Some(new_title) => world.change(new, titled(new_title), Telling::Nobody).await,
        None => world.delete(new, Telling::Nobody).await,
    };
    done(outcome.unwrap());
    world.calendar = own;
}

/// Somebody changes the new one on another device before the move is over. Neither is deleted, and that is an outcome of its own: the same move,
/// asked for again, writes nothing and makes no third one, and goes on once one of the two is gone.
#[tokio::test]
async fn both_stay_when_the_new_one_was_changed_and_no_third_one_is_made() {
    for from in 0..4 {
        for into in 0..4 {
            for stages in 1..=2 {
                let mut pair = Pair::of(from, Some(into)).await;
                pair.here.put_review(false);
                pair.here.read().await;
                let plan = pair.plan("Design review").await;
                let call = pair.call("Design review", Telling::Nobody);
                let what = format!("{}, after {stages}", pair.name());
                let mut kept = stored(&plan.kept);
                for _ in 0..stages {
                    match pair.send(&call, &kept, Attempt::First).await.unwrap() {
                        MoveOutcome::GoesOn(next) => kept = stored(&next),
                        other => panic!("{what}: {other:?}"),
                    }
                }
                act_there(&mut pair, "Design review", Some("Review")).await;
                let told = pair.told();
                for attempt in [Attempt::First, Attempt::Again, Attempt::Again] {
                    let text = (&kept, attempt);
                    let (outcome, _) = go_on(&mut pair, &call, text, true, &what).await;
                    assert!(
                        matches!(outcome, Ok(MoveOutcome::BothStay(_))),
                        "{what}: {outcome:?}"
                    );
                    let (here, there) = pair.agendas().await;
                    assert_eq!(here, ["03-16 13:00 Design review"], "{what}");
                    assert_eq!(there, ["03-16 13:00 Review"], "{what}");
                }
                assert_eq!(pair.told(), told, "{what}");
                // The user keeps the new one.
                pair.here.delete_elsewhere(&call.event).await;
                let text = (&kept, Attempt::Again);
                let (outcome, _) = go_on(&mut pair, &call, text, true, &what).await;
                assert!(matches!(outcome, Ok(MoveOutcome::Done(_))), "{what}");
                let (here, there) = pair.agendas().await;
                assert_eq!((here.len(), there.len()), (0, 1), "{what}");
            }
        }
    }
}

/// The new one is there, its guests are invited, and nobody heard of that. Somebody changes it, and then it is asked for again: nobody is
/// invited a second time.
#[tokio::test]
async fn guests_hear_nothing_twice_of_a_new_one_that_was_changed() {
    for from in 0..4 {
        for into in 0..4 {
            let mut pair = Pair::of(from, Some(into)).await;
            let (title, telling) = Scene::WithBen.set(&mut pair).await;
            let plan = pair.plan(title).await;
            let call = pair.call(title, telling);
            let what = pair.name();
            // The answer of the whole first stage is lost.
            let made = pair.send(&call, &plan.kept, Attempt::First).await.unwrap();
            assert!(matches!(made, MoveOutcome::GoesOn(_)), "{what}: {made:?}");
            let to = pair.to.clone();
            let world = pair.there.as_mut().unwrap();
            let own = std::mem::replace(&mut world.calendar, to);
            world.agenda_anew().await;
            let new = world.seen(title, None);
            done(world.change(new, titled("Review"), telling).await.unwrap());
            world.calendar = own;
            let told = pair.told();
            for _ in 0..2 {
                let text = (&plan.kept, Attempt::Again);
                let (outcome, _) = go_on(&mut pair, &call, text, true, &what).await;
                assert!(
                    matches!(outcome, Ok(MoveOutcome::BothStay(_))),
                    "{what}: {outcome:?}"
                );
            }
            assert_eq!(pair.told(), told, "{what}");
            let (here, there) = pair.agendas().await;
            assert_eq!((here.len(), there.len()), (1, 1), "{what}");
        }
    }
}

/// The new one was changed while it was still being made, and the user deletes it: then nothing is left, which is told as that.
#[tokio::test]
async fn once_the_changed_one_is_gone_the_move_left_nothing() {
    for from in 0..4 {
        let mut pair = Pair::of(from, Some((from + 1) % 4)).await;
        pair.here.put_review(false);
        pair.here.read().await;
        let plan = pair.plan("Design review").await;
        let call = pair.call("Design review", Telling::Nobody);
        let what = pair.name();
        let mut kept = stored(&plan.kept);
        for _ in 0..2 {
            match pair.send(&call, &kept, Attempt::First).await.unwrap() {
                MoveOutcome::GoesOn(next) => kept = stored(&next),
                other => panic!("{what}: {other:?}"),
            }
        }
        act_there(&mut pair, "Design review", Some("Review")).await;
        let both = pair.send(&call, &kept, Attempt::First).await;
        assert!(matches!(both, Ok(MoveOutcome::BothStay(_))), "{what}");
        act_there(&mut pair, "Review", None).await;
        let text = (&kept, Attempt::Again);
        let (outcome, _) = go_on(&mut pair, &call, text, true, &what).await;
        assert!(
            matches!(outcome, Ok(MoveOutcome::ChangedElsewhere(_))),
            "{what}: {outcome:?}"
        );
        let (here, there) = pair.agendas().await;
        assert_eq!((here.len(), there.len()), (1, 0), "{what}");
    }
}

/// It changes in the instant after it was read and before the new one is made: people are not invited to that.
#[tokio::test]
async fn nobody_is_invited_to_what_changed_since() {
    for from in 0..4 {
        for into in [0, 1] {
            for deletes in [true, false] {
                let mut pair = Pair::of(from, Some(into)).await;
                let id = pair.here.put_review(true);
                pair.here.read().await;
                let plan = pair.plan("Design review").await;
                let call = pair.call("Design review", Telling::People);
                let what = format!("{}, deletes: {deletes}", pair.name());
                let sent = pair.run(&call, &plan);
                let target = pair.target();
                let outcome = target.among(sent, async |_, step| {
                    if step == 0 && deletes {
                        pair.here.delete_elsewhere(&id).await;
                    } else if step == 0 {
                        pair.here.rename_elsewhere(&id, "Review");
                    }
                });
                match outcome.await.unwrap() {
                    // The bare one was made already, and is the last there is.
                    MoveOutcome::Done(moved) => {
                        assert!(deletes && !moved.is_as_wished, "{what}");
                    }
                    MoveOutcome::ChangedElsewhere(_) => assert!(!deletes, "{what}"),
                    other => panic!("{what}: {other:?}"),
                }
                assert_eq!(pair.target().told(), 0, "{what}");
                let (here, there) = pair.agendas().await;
                assert_eq!(
                    (here.len(), there.len()),
                    (usize::from(!deletes), usize::from(deletes)),
                    "{what}"
                );
            }
        }
    }
}

/// The user agreed to lose no answer. Once the new one is being made, one more is no reason to stop.
#[tokio::test]
async fn an_answer_since_is_asked_about_until_it_began() {
    for from in 0..4 {
        for is_late in [false, true] {
            let mut pair = Pair::of(from, Some((from + 1) % 4)).await;
            let name = pair.name();
            let id = pair.here.put_review(true);
            pair.here.read().await;
            let plan = pair.plan("Design review").await;
            let call = pair.call("Design review", Telling::People);
            if !is_late {
                pair.here.ben_accepts(&id);
            }
            let mut has_answered = !is_late;
            let outcome = pair.act_with(&call, &plan, async |pair, _| {
                if !std::mem::replace(&mut has_answered, true) {
                    pair.here.ben_accepts(&id);
                }
            });
            let outcome = outcome.await.unwrap();
            let (here, there) = pair.agendas().await;
            let sizes = (here.len(), there.len());
            if is_late {
                assert!(
                    matches!(outcome, MoveOutcome::Done(_)),
                    "{name}: {outcome:?}"
                );
                assert_eq!(sizes, (0, 1), "{name}");
            } else {
                let is_asked = matches!(outcome, MoveOutcome::ChangedElsewhere(_));
                assert!(is_asked, "{name}: {outcome:?}");
                assert_eq!(sizes, (1, 0), "{name}");
            }
        }
    }
}

/// Exchange that brings a day back: before anybody is invited, and because they are.
#[tokio::test]
async fn a_day_that_comes_back_is_named_and_nothing_stays() {
    for with_ben in [false, true] {
        let mut pair = Pair::of(1, Some(0)).await;
        furnish(&mut pair.here, with_ben).await;
        let plan = pair.plan("Stand-up").await;
        let telling = if with_ben {
            Telling::People
        } else {
            Telling::Nobody
        };
        let call = pair.call("Stand-up", telling);
        let to = pair.to.clone();
        let mut is_back = false;
        let sent = pair.run(&call, &plan);
        let outcome = pair.target().among(sent, async |world, _| {
            let Fake::Microsoft(fake) = &world.fake else {
                unreachable!()
            };
            let is_time = if with_ben {
                world.told() > 0
            } else {
                fake.mailbox().wrote("_2027-04-12") > 0
            };
            if is_back || !is_time {
                return;
            }
            is_back = true;
            let made = world.series_in(&to).await;
            // The same time said again is what makes Exchange count the series anew.
            let time = json!({"dateTime": "2027-03-15T09:00:00", "timeZone": BERLIN});
            let mut mailbox = fake.mailbox();
            let calendar = mailbox.calendar();
            calendar.change_elsewhere(made.as_str(), &json!({"start": time}));
        });
        let outcome = outcome.await.unwrap();
        assert!(is_back);
        assert_eq!(
            outcome,
            MoveOutcome::WouldComeBack(vec![key(3, 22, 9)]),
            "with Ben: {with_ben}"
        );
        let (here, there) = pair.agendas().await;
        assert_eq!((here.len(), there.len()), (5, 0), "with Ben: {with_ben}");
    }
}

/// What somebody does after the database was saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Since {
    Nothing,
    Renamed,
    RenamedThere,
    DeletedThere,
}

fn requests(pair: &Pair) -> [usize; 2] {
    let there = pair.there.as_ref().map_or(0, World::requests);
    [pair.here.requests(), there]
}

/// Goes on with a move from an older text until it is over, and after every try looks whether one of the two is there. Says how many
/// requests the first one took.
async fn go_on(
    pair: &mut Pair,
    call: &MoveCall,
    (text, attempt): (&Kept, Attempt),
    is_one_there: bool,
    what: &str,
) -> (Result<MoveOutcome, CalendarError>, [usize; 2]) {
    let (mut kept, mut attempt) = (stored(text), attempt);
    let before = requests(pair);
    let mut first = None;
    for _ in 0..12 {
        let outcome = pair.send(call, &kept, attempt).await;
        let now = requests(pair);
        let first = *first.get_or_insert([now[0] - before[0], now[1] - before[1]]);
        let (here, there) = pair.agendas().await;
        assert!(
            !is_one_there || here.len() + there.len() > 0,
            "{what}: gone from both after {outcome:?}"
        );
        match outcome {
            Ok(MoveOutcome::GoesOn(next)) => (kept, attempt) = (stored(&next), Attempt::First),
            Err(error) if !is_over(&error) => attempt = Attempt::Again,
            outcome => return (outcome, first),
        }
    }
    panic!("{what}: it comes to no end");
}

/// A database saved when the move was at `old` is put back when it was at `real`, and somebody did something `since`. Then it is asked for,
/// and breaks off at the request `cut` of one of the two sides. Returns how many requests the first try took, and `None` when there is no
/// such state.
async fn put_back(
    (from, into): (usize, Option<usize>),
    scene: Scene,
    (old, real): (usize, usize),
    since: Since,
    attempt: Attempt,
    cut: Option<(usize, usize, Mishap)>,
) -> Option<[usize; 2]> {
    let mut pair = Pair::of(from, into).await;
    let what = format!(
        "{}, {scene:?}: at {old} put back at {real}, {since:?}, {attempt:?}, {cut:?}",
        pair.name()
    );
    let (title, telling) = scene.set(&mut pair).await;
    let plan = pair.plan(title).await;
    let call = pair.call(title, telling);
    let mut texts = vec![stored(&plan.kept)];
    for _ in 0..real {
        let last = texts.last().unwrap();
        match pair.send(&call, last, Attempt::First).await.unwrap() {
            MoveOutcome::GoesOn(next) => texts.push(stored(&next)),
            MoveOutcome::Done(_) => break,
            other => panic!("{what}: {other:?}"),
        }
    }
    let (here, there) = pair.agendas().await;
    let (is_left, was_made) = (!here.is_empty(), !there.is_empty());
    match since {
        Since::Renamed if is_left => pair.here.rename_elsewhere(&call.event, "Review"),
        Since::RenamedThere | Since::DeletedThere if was_made => {
            let to = pair.to.clone();
            let world = pair.there.as_mut().unwrap_or(&mut pair.here);
            let own = std::mem::replace(&mut world.calendar, to);
            world.agenda_anew().await;
            let new = world.seen(title, None);
            let outcome = if since == Since::RenamedThere {
                world.change(new, titled("Review"), telling).await
            } else {
                world.delete(new, telling).await
            };
            done(outcome.unwrap());
            world.calendar = own;
        }
        Since::Nothing => {}
        _ => return None,
    }
    let is_one_there = is_left || since != Since::DeletedThere;
    let (_, left_over) = pair.agendas().await;
    if let Some((side, request, mishap)) = cut {
        let failing = if side == 0 { &pair.here } else { pair.target() };
        failing.cut_after(request, mishap);
    }
    let start = (texts.get(old)?, attempt);
    let (outcome, first) = go_on(&mut pair, &call, start, is_one_there, &what).await;
    let (here, there) = pair.agendas().await;
    let sizes = (here.len(), there.len());
    if since == Since::Nothing {
        assert!(
            matches!(outcome, Ok(MoveOutcome::Done(_))),
            "{what}: {outcome:?}"
        );
        assert_eq!(sizes, (0, scene.lines()), "{what}");
    } else if is_one_there {
        assert!(sizes.0 + sizes.1 > 0, "{what}: {outcome:?}");
    } else {
        assert!(
            matches!(outcome, Ok(MoveOutcome::Gone)),
            "{what}: {outcome:?}"
        );
        // Nothing is made anew. Whether single meetings that differ go with their series Google says nowhere, and the fake one keeps them:
        // that is of the deletion, and no more than it left may be there.
        let may_be_left = scene == Scene::Series && into == Some(1);
        assert!(may_be_left || left_over.is_empty(), "{what}: {left_over:?}");
        assert!(here.is_empty(), "{what}: {here:?}");
        assert!(
            there.iter().all(|line| left_over.contains(line)),
            "{what}: {there:?} of {left_over:?}"
        );
    }
    if matches!(since, Since::Renamed | Since::RenamedThere) {
        let mut all = here.iter().chain(&there);
        assert!(
            all.any(|line| line.contains("Review")),
            "{what}: what somebody wrote is gone: {here:?} {there:?}"
        );
    }
    Some(first)
}

/// Whatever an older database says, and wherever it breaks off: one of the two is always there, in the end there is one alone, and what
/// somebody else wrote is in it or beside it.
async fn an_older_database(from: usize, into: Option<usize>, scene: Scene, breaks_off: bool) {
    let sinces = [
        Since::Nothing,
        Since::Renamed,
        Since::RenamedThere,
        Since::DeletedThere,
    ];
    let mut states = 0;
    for real in 0..=3 {
        for old in 0..=real.min(2) {
            for since in sinces {
                for attempt in [Attempt::First, Attempt::Again] {
                    let ways = (from, into);
                    let at = (old, real);
                    let first = put_back(ways, scene, at, since, attempt, None).await;
                    let Some(first) = first else { continue };
                    states += 1;
                    if !breaks_off {
                        continue;
                    }
                    for (side, count) in first.into_iter().enumerate() {
                        for request in 0..count {
                            for mishap in [Mishap::Refused, Mishap::LostAnswer] {
                                let cut = Some((side, request, mishap));
                                put_back(ways, scene, at, since, attempt, cut).await;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(states > 8, "{from} to {into:?}: {states}");
}

macro_rules! put_back {
    ($($name:ident: $from:expr;)*) => {$(
        #[tokio::test]
        async fn $name() {
            for into in [None, Some(0), Some(1), Some(2), Some(3)] {
                // Each request is one of the same two servers' whichever pair they are.
                let breaks_off = into.is_none_or(|into| into == ($from + 1) % 4);
                an_older_database($from, into, Scene::WithBen, breaks_off).await;
            }
            an_older_database($from, Some(($from + 1) % 4), Scene::Series, false).await;
        }
    )*};
}

put_back! {
    an_older_database_loses_nothing_of_microsoft: 0;
    an_older_database_loses_nothing_of_google: 1;
    an_older_database_loses_nothing_of_a_scheduling_server: 2;
    an_older_database_loses_nothing_of_a_plain_server: 3;
}
