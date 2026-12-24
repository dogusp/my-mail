//! What others do while an event is on its way, and what is refused in the middle of it: what somebody did counts, nobody is
//! invited to what is gone, and nothing stays twice.

use my_mail_dav::fake::Fault;
use my_mail_model::{MoveOutcome, Telling};
use my_mail_provider::ErrorKind;
use serde_json::json;

use super::{Pair, Pause, SERIES, furnish, is_over};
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

/// A try breaks off at any request, and before the next one somebody deletes or changes the event. Then it is theirs that
/// counts: nothing is made again of what is gone, and nobody is invited to it.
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
    failing.fail_after(request, mishap);
    // How many had heard of the new one when somebody acted, and whether its deletion here may have been asked for.
    let mut stages = 0;
    let mut acted = None;
    let outcome = pair
        .act_with(&call, &plan, async |pair, pause| {
            stages += usize::from(pause == Pause::NextStage);
            if pause == Pause::Failure && acted.is_none() && pair.here.count() == 1 {
                acted = Some((pair.target().told(), stages == 2 && side == 0));
                if deletes {
                    pair.here.delete_elsewhere(&call.event).await;
                } else {
                    pair.here.rename_elsewhere(&call.event, "Review");
                }
            }
        })
        .await;
    let outcome = outcome.unwrap_or_else(|error| panic!("{what}: {error}"));
    let (here, there) = pair.agendas().await;
    let sizes = (here.len(), there.len());
    let Some((invited, may_be_asked)) = acted else {
        assert!(
            matches!(outcome, MoveOutcome::Done(_)),
            "{what}: {outcome:?}"
        );
        assert_eq!(sizes, (0, scene.lines()), "{what}");
        return;
    };
    match outcome {
        MoveOutcome::Gone => {
            assert!(deletes, "{what}");
            assert_eq!(sizes, (0, 0), "{what}");
        }
        MoveOutcome::ChangedElsewhere(_) => {
            assert!(!deletes, "{what}");
            assert_eq!(sizes, (scene.lines(), 0), "{what}");
            assert!(here.iter().any(|line| line.ends_with("Review")), "{what}");
        }
        // Whose deletion it was nobody can tell then, and the new one is the last there is.
        MoveOutcome::Done(_) => {
            assert!(deletes && may_be_asked, "{what}");
            assert_eq!(sizes, (0, scene.lines()), "{what}");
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
                assert_eq!(there, [""; 0], "{what}");
                if act == Act::Delete {
                    assert!(matches!(outcome, MoveOutcome::Gone), "{what}: {outcome:?}");
                    assert_eq!(here, [""; 0], "{what}");
                } else {
                    assert!(
                        matches!(outcome, MoveOutcome::ChangedElsewhere(_)),
                        "{what}: {outcome:?}"
                    );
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
                    MoveOutcome::Gone => assert!(deletes, "{what}"),
                    MoveOutcome::ChangedElsewhere(_) => assert!(!deletes, "{what}"),
                    other => panic!("{what}: {other:?}"),
                }
                assert_eq!(pair.target().told(), 0, "{what}");
                let (here, there) = pair.agendas().await;
                assert_eq!(
                    (here.len(), there.len()),
                    (usize::from(!deletes), 0),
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
