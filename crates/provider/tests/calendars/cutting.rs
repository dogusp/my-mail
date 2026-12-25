//! "This one and all later ones" at each of them: what is lost is said before, what was called off stays called off, nothing
//! is ever missing or there twice, and people hear of it once, whichever call fails.

use my_mail_model::{
    CutPart, CutPlan, CutSince, CutStart, EventField, EventOutcome, EventSeen, EventWish,
    EventWork, LinkLoss, NewItemKey, OccurrenceKey, RepeatEnd, RepeatOn, RepeatRule, Telling,
    Weekday, WholeLosses, WholeStart,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};

use crate::world::{BEN, Fake, Mishap, World, at, day, done, hour, key};
use crate::{ben, titled, weekly, with_series};

fn cut_at() -> OccurrenceKey {
    key(4, 5, 9)
}

/// "Stand-up" on six Mondays from 15 March at nine, with Ben. Before 5 April the 22 March is called off and 29 March has
/// another title; after it 12 April is at eleven and 19 April is called off.
async fn furnish(world: &mut World) {
    let says = EventWish {
        repeats: Some(Some(weekly())),
        people: Some(vec![ben()]),
        ..titled("Stand-up")
    };
    let made = world.create(hour(3, 15, 9), says, Telling::People).await;
    done(made.unwrap());
    world.read().await;
    for (on, wish) in [
        (key(3, 29, 9), titled("Long stand-up")),
        (key(4, 12, 9), at_eleven(4, 12)),
    ] {
        let seen = world.seen("Stand-up", Some(on));
        let changed = world.change(seen, wish, Telling::People).await;
        done(changed.unwrap());
    }
    for on in [key(3, 22, 9), key(4, 19, 9)] {
        let seen = world.seen("Stand-up", Some(on));
        done(world.delete(seen, Telling::People).await.unwrap());
    }
    world.read().await;
    assert_eq!(
        world.agenda_anew().await,
        [
            "03-15 09:00 Stand-up",
            "03-29 09:00 Long stand-up",
            "04-05 09:00 Stand-up",
            "04-12 11:00 Stand-up",
        ],
        "{}",
        world.name
    );
}

fn at_eleven(month: u8, of: u8) -> EventWish {
    EventWish {
        time: Some(hour(month, of, 11)),
        ..EventWish::default()
    }
}

/// From 5 April on at ten, with another title.
fn wish() -> EventWish {
    EventWish {
        time: Some(hour(4, 5, 10)),
        ..titled("Short stand-up")
    }
}

/// What the calendar shows afterwards. A file keeps what differs.
///
/// The fake Exchange gives up what was different before the cut too, once the rule changes. Whether the real one does is
/// said nowhere, so that must not go unsaid: `is_named` looks for it.
fn expected(world: &World) -> [&'static str; 4] {
    let is_file = matches!(world.fake, Fake::Dav(_));
    [
        "03-15 09:00 Stand-up",
        if world.is_microsoft() {
            "03-29 09:00 Stand-up"
        } else {
            "03-29 09:00 Long stand-up"
        },
        "04-05 10:00 Short stand-up",
        if is_file {
            "04-12 11:00 Stand-up"
        } else {
            "04-12 10:00 Short stand-up"
        },
    ]
}

/// Whether what was lost before the cut is named, and only that.
fn is_named(world: &World, since: &CutSince) -> bool {
    match since {
        CutSince::These(since) if world.is_microsoft() => {
            let [lost] = since.put_back.as_slice() else {
                return false;
            };
            lost.key == key(3, 29, 9) && lost.parts.contains(&CutPart::Title)
        }
        CutSince::Nothing => !world.is_microsoft(),
        // Google's meetings are gone after the cut, and nobody can say whether somebody called one off in that moment.
        _ => matches!(world.fake, Fake::Google(_)),
    }
}

async fn plan(world: &World, wish: Option<&EventWish>) -> CutPlan {
    match world.plan("Stand-up", cut_at(), wish).await.unwrap() {
        CutStart::Cut(plan) => *plan,
        other => panic!("{}: {other:?}", world.name),
    }
}

fn work(world: &World, wish: EventWish) -> EventWork {
    EventWork::Cut {
        seen: world.seen("Stand-up", Some(cut_at())),
        wish: Box::new(wish),
        key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
    }
}

#[tokio::test]
async fn what_is_lost_is_said_before_and_nothing_else_is_lost() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let series = world.shelf.event("Stand-up").event.id.clone();
        world.ben_accepts(&series);
        world.read().await;
        let writes = world.writes();
        let plan = plan(&world, Some(&wish())).await;
        assert_eq!(world.writes(), writes, "{}", world.name);
        assert_eq!(plan.called_off, [key(4, 19, 9)], "{}", world.name);
        let [answer] = plan.losses.answers.as_slice() else {
            panic!("{}: {:?}", world.name, plan.losses.answers);
        };
        assert_eq!(answer.who.address.as_str(), BEN);
        assert!(plan.losses.files.is_empty() && plan.losses.online.is_none());
        if matches!(world.fake, Fake::Dav(_)) {
            assert_eq!(plan.losses.changed, [], "{}", world.name);
        } else {
            let [lost] = plan.losses.changed.as_slice() else {
                panic!("{}: {:?}", world.name, plan.losses.changed);
            };
            assert_eq!(lost.key, key(4, 12, 9), "{}", world.name);
            assert!(lost.parts.contains(&CutPart::Time), "{}", world.name);
            assert!(!lost.parts.contains(&CutPart::Title), "{}", world.name);
        }
        // Whoever is not invited any more is not asked again.
        let alone = EventWish {
            people: Some(Vec::new()),
            ..wish()
        };
        let CutStart::Cut(plan) = world
            .plan("Stand-up", cut_at(), Some(&alone))
            .await
            .unwrap()
        else {
            panic!("{}", world.name);
        };
        assert_eq!(plan.losses.answers, [], "{}", world.name);
    }
}

#[tokio::test]
async fn what_a_change_of_the_whole_series_takes_is_said_before() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let writes = world.writes();
        let later = EventWish {
            time: Some(hour(3, 15, 10)),
            ..EventWish::default()
        };
        let start = world.plan_whole("Stand-up", &later).await.unwrap();
        let WholeStart::Ready(losses) = start else {
            panic!("{}: {start:?}", world.name);
        };
        if world.is_microsoft() {
            let changed: Vec<_> = losses.changed.iter().map(|lost| lost.key).collect();
            assert_eq!(changed, [key(3, 29, 9), key(4, 12, 9)]);
            assert_eq!(losses.changed[0].parts, [CutPart::Title]);
            assert_eq!(losses.called_off, [key(3, 22, 9), key(4, 19, 9)]);
        } else {
            assert!(losses.is_empty(), "{}: {losses:?}", world.name);
        }
        // Another title sets nothing back.
        let start = world.plan_whole("Stand-up", &titled("Coffee")).await;
        let nothing = WholeStart::Ready(WholeLosses::default());
        assert_eq!(start.unwrap(), nothing, "{}", world.name);
        assert_eq!(world.writes(), writes, "{}", world.name);
        if !world.is_microsoft() {
            continue;
        }
        // Somebody else gives the series another title, and then deletes it.
        let known = world.shelf.clone();
        let seen = world.seen("Stand-up", None);
        done(
            world
                .change(seen, titled("Sit-down"), Telling::People)
                .await
                .unwrap(),
        );
        let now = std::mem::replace(&mut world.shelf, known.clone());
        let start = world.plan_whole("Stand-up", &later).await.unwrap();
        assert!(
            matches!(start, WholeStart::ChangedElsewhere(_)),
            "{start:?}"
        );
        world.shelf = now;
        let seen = world.seen("Sit-down", None);
        done(world.delete(seen, Telling::People).await.unwrap());
        world.shelf = known;
        let start = world.plan_whole("Stand-up", &later).await.unwrap();
        assert_eq!(start, WholeStart::Gone);
    }
}

#[tokio::test]
async fn a_series_is_cut_and_what_was_called_off_stays_so() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let told = world.told();
        let outcome = world
            .cut("Stand-up", cut_at(), wish(), Telling::People)
            .await;
        let EventOutcome::Cut { saved, since } = outcome.unwrap() else {
            panic!("{}", world.name);
        };
        assert!(saved.is_as_wished, "{}", world.name);
        assert!(is_named(&world, &since), "{}: {since:?}", world.name);
        // What the call said is what a reading says; Microsoft counts the meetings itself, in the next round.
        if !world.is_microsoft() {
            assert_eq!(world.agenda(), expected(&world), "{}", world.name);
        }
        assert_eq!(
            world.agenda_anew().await,
            expected(&world),
            "{}",
            world.name
        );
        assert_eq!(world.count(), 2, "{}", world.name);
        if !matches!(world.name, "a plain server") {
            assert!(world.told() > told, "{}", world.name);
        }
    }
}

/// The same with a failure at each single call, before and after it is done.
async fn whichever_call_fails(which: usize) {
    let mut world = World::gated(which).await;
    furnish(&mut world).await;
    let agreed = plan(&world, Some(&wish())).await;
    let before = (world.requests(), world.told());
    let work_ = work(&world, wish());
    let cut = world
        .act_from(work_, Telling::People, Some(agreed.kept))
        .await;
    assert!(matches!(cut.unwrap(), EventOutcome::Cut { .. }));
    let calls = world.requests() - before.0;
    let told = world.told() - before.1;
    assert!(calls >= 2, "{}", world.name);
    for call in 0..calls {
        for mishap in [Mishap::Refused, Mishap::LostAnswer] {
            let mut world = World::gated(which).await;
            furnish(&mut world).await;
            let agreed = plan(&world, Some(&wish())).await;
            let before = world.told();
            world.fail_after(call, mishap);
            let work_ = work(&world, wish());
            let cut = world
                .act_from(work_, Telling::People, Some(agreed.kept))
                .await;
            let what = format!("{}, {mishap:?} at call {call} of {calls}", world.name);
            let outcome = cut.unwrap_or_else(|error| panic!("{what}: {error}"));
            let EventOutcome::Cut { since, .. } = outcome else {
                panic!("{what}: {outcome:?}");
            };
            assert!(is_named(&world, &since), "{what}: {since:?}");
            assert_eq!(world.agenda_anew().await, expected(&world), "{what}");
            assert_eq!(world.count(), 2, "{what}");
            // Google's fake counts requests and not mails: one that was lost is asked again.
            if !matches!(world.fake, Fake::Google(_)) {
                assert_eq!(world.told() - before, told, "{what}");
            }
        }
    }
}

#[tokio::test]
async fn microsoft_loses_and_doubles_nothing_whichever_call_fails() {
    whichever_call_fails(0).await;
}

#[tokio::test]
async fn google_loses_and_doubles_nothing_whichever_call_fails() {
    whichever_call_fails(1).await;
}

#[tokio::test]
async fn a_scheduling_server_loses_and_doubles_nothing_whichever_call_fails() {
    whichever_call_fails(2).await;
}

#[tokio::test]
async fn a_plain_server_loses_and_doubles_nothing_whichever_call_fails() {
    whichever_call_fails(3).await;
}

#[tokio::test]
async fn a_series_that_changed_since_is_asked_about_anew() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let agreed = plan(&world, Some(&wish())).await;
        let series = world.shelf.event("Stand-up").event.id.clone();
        world.rename_elsewhere(&series, "Daily");
        let work = work(&world, wish());
        let outcome = world
            .act_from(work, Telling::People, Some(agreed.kept))
            .await;
        assert!(
            matches!(outcome, Ok(EventOutcome::ChangedElsewhere(_))),
            "{}: {outcome:?}",
            world.name
        );
        assert_eq!(world.count(), 1, "{}", world.name);
        world.agenda_anew().await;
        assert!(world.shelf.has("Daily"), "{}", world.name);
    }
}

#[tokio::test]
async fn from_the_first_on_it_is_the_whole_series() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let wish = titled("Short stand-up");
        let first = key(3, 15, 9);
        let start = world.plan("Stand-up", first, Some(&wish)).await.unwrap();
        assert_eq!(
            start,
            CutStart::Whole(Some(Box::new(wish))),
            "{}",
            world.name
        );
        let start = world.plan("Stand-up", first, None).await.unwrap();
        assert_eq!(start, CutStart::Whole(None), "{}", world.name);
        let start = world.plan("Stand-up", key(3, 16, 9), None).await.unwrap();
        assert_eq!(start, CutStart::Gone, "{}", world.name);
    }
}

#[tokio::test]
async fn when_all_before_is_called_off_the_time_is_said_of_the_first() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", Some(key(3, 15, 9)));
        done(world.delete(seen, Telling::Nobody).await.unwrap());
        world.read().await;
        let wish = EventWish {
            time: Some(hour(3, 22, 10)),
            ..EventWish::default()
        };
        let start = world.plan("Stand-up", key(3, 22, 9), Some(&wish)).await;
        match start.unwrap() {
            CutStart::Whole(Some(wish)) => {
                assert!(!world.is_microsoft());
                assert_eq!(wish.time, Some(hour(3, 15, 10)), "{}", world.name);
            }
            CutStart::Cut(plan) => {
                assert!(world.is_microsoft(), "{}", world.name);
                assert!(plan.losses.is_empty());
            }
            other => panic!("{}: {other:?}", world.name),
        }
    }
}

#[tokio::test]
async fn all_later_ones_are_deleted_and_the_earlier_stay_as_they_are() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let plan = plan(&world, None).await;
        assert!(plan.losses.is_empty(), "{}", world.name);
        let seen = world.seen("Stand-up", Some(cut_at()));
        let ended = world
            .act_from(EventWork::End { seen }, Telling::People, Some(plan.kept))
            .await;
        match ended.unwrap() {
            EventOutcome::Cut { since, .. } => {
                assert!(world.is_microsoft() && is_named(&world, &since));
            }
            outcome => assert!(!world.is_microsoft() && done(outcome).is_as_wished),
        }
        let left = ["03-15 09:00 Stand-up", "03-29 09:00 Long stand-up"];
        let is_put_back = world.is_microsoft();
        let left = if is_put_back {
            // The fake Exchange gives them up when a rule changes; what it was is said.
            ["03-15 09:00 Stand-up", "03-29 09:00 Stand-up"]
        } else {
            left
        };
        if !is_put_back {
            assert_eq!(world.agenda(), left, "{}", world.name);
        }
        assert_eq!(world.agenda_anew().await, left, "{}", world.name);
        assert_eq!(world.count(), 1, "{}", world.name);
    }
}

#[tokio::test]
async fn deleting_the_later_ones_is_done_once_whichever_call_fails() {
    for which in 0..4 {
        for mishap in [Mishap::Refused, Mishap::LostAnswer] {
            let mut usual = None;
            for call in 0.. {
                let mut world = World::gated(which).await;
                furnish(&mut world).await;
                let plan = plan(&world, None).await;
                let (told, asked) = (world.told(), world.requests());
                world.fail_after(call, mishap);
                let seen = world.seen("Stand-up", Some(cut_at()));
                let ended = world
                    .act_from(EventWork::End { seen }, Telling::People, Some(plan.kept))
                    .await;
                let what = format!("{}, {mishap:?} at call {call}", world.name);
                let ended = ended.unwrap_or_else(|error| panic!("{what}: {error}"));
                assert!(
                    matches!(ended, EventOutcome::Done(_) | EventOutcome::Cut { .. }),
                    "{what}: {ended:?}"
                );
                let calls = world.requests() - asked;
                world.recover();
                assert_eq!(world.agenda_anew().await.len(), 2, "{what}");
                if matches!(world.name, "Microsoft" | "a scheduling server") {
                    let told = world.told() - told;
                    assert_eq!(told, *usual.get_or_insert(told), "{what}");
                }
                if calls <= call {
                    // It was done before that call: every one had its turn.
                    break;
                }
            }
        }
    }
}

#[tokio::test]
async fn another_rule_keeps_what_was_called_off_where_it_has_that_day() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let rule = RepeatRule {
            every: 1,
            on: RepeatOn::Weeks {
                days: [Weekday::Monday, Weekday::Thursday].into_iter().collect(),
                starts: Weekday::Monday,
            },
            ends: RepeatEnd::On(day(4, 23)),
        };
        let wish = EventWish {
            repeats: Some(Some(rule)),
            ..titled("Short stand-up")
        };
        let outcome = world.cut("Stand-up", cut_at(), wish, Telling::People).await;
        assert!(matches!(outcome, Ok(EventOutcome::Cut { .. })));
        let agenda = world.agenda_anew().await;
        let has = |line: &str| agenda.iter().any(|one| one.starts_with(line));
        assert!(has("04-05") && has("04-08") && has("04-12") && has("04-22"));
        assert!(!has("04-19"), "{}: {agenda:?}", world.name);
    }
}

#[tokio::test]
async fn the_later_ones_become_one_meeting() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let wish = EventWish {
            repeats: Some(None),
            ..titled("Last stand-up")
        };
        let outcome = world.cut("Stand-up", cut_at(), wish, Telling::Nobody).await;
        assert!(
            matches!(outcome, Ok(EventOutcome::Cut { .. })),
            "{}: {outcome:?}",
            world.name
        );
        let agenda = world.agenda_anew().await;
        assert_eq!(agenda.len(), 4, "{}", world.name);
        assert_eq!(agenda[3], "04-05 09:00 Last stand-up", "{}", world.name);
    }
}

#[tokio::test]
async fn what_cannot_be_cut_is_refused_before_anything_is_written() {
    for mut world in World::all().await {
        world.put_review(false);
        with_series(&mut world).await;
        let writes = world.writes();
        let nothing = world.plan("Design review", cut_at(), None).await;
        let refusal = nothing.unwrap_err();
        assert_eq!(
            refusal.refusal(),
            Some(Refusal::Invalid("no series")),
            "{}",
            world.name
        );
        // A cut at no occurrence, and one with the event's kept text in place of the plan's.
        let kept = world.kept(&world.seen("Stand-up", None));
        for occurrence in [None, Some(cut_at())] {
            let work = EventWork::Cut {
                seen: EventSeen {
                    occurrence,
                    ..world.seen("Stand-up", None)
                },
                wish: Box::new(wish()),
                key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
            };
            let call = world.call(work, Telling::Nobody);
            let sent = world.send(&call, Some(&kept), Attempt::First).await;
            let is_file = matches!(world.fake, Fake::Dav(_));
            if occurrence.is_none() || !is_file {
                assert!(sent.unwrap_err().refusal().is_some(), "{}", world.name);
                assert_eq!(world.writes(), writes, "{}", world.name);
            }
        }
    }
}

#[tokio::test]
async fn nobody_hears_of_a_cut_unasked() {
    for mut world in World::all().await {
        furnish(&mut world).await;
        let (told, writes) = (world.told(), world.writes());
        let refused = world
            .cut("Stand-up", cut_at(), wish(), Telling::Nobody)
            .await;
        if matches!(world.name, "Microsoft" | "a scheduling server") {
            let refusal = refused.unwrap_err();
            assert_eq!(
                refusal.refusal(),
                Some(Refusal::WouldTell),
                "{}",
                world.name
            );
            assert_eq!(world.writes(), writes, "{}", world.name);
        } else {
            assert!(matches!(refused, Ok(EventOutcome::Cut { .. })));
        }
        assert_eq!(world.told(), told, "{}", world.name);
    }
}

#[tokio::test]
async fn a_counted_rule_is_not_guessed_at_from_another_meeting() {
    for mut world in World::all().await {
        if world.is_microsoft() {
            continue;
        }
        with_series(&mut world).await;
        let seen = world.seen("Stand-up", Some(key(3, 15, 9)));
        done(world.delete(seen, Telling::Nobody).await.unwrap());
        world.read().await;
        let wish = EventWish {
            repeats: Some(Some(weekly())),
            ..EventWish::default()
        };
        let start = world.plan("Stand-up", key(3, 22, 9), Some(&wish)).await;
        let refusal = start.unwrap_err();
        let expected = Refusal::Unsupported(EventField::Repeats);
        assert_eq!(refusal.refusal(), Some(expected), "{}", world.name);
    }
}

#[tokio::test]
async fn an_online_meeting_at_microsoft_gets_another_link() {
    let mut world = World::microsoft().await;
    let says = EventWish {
        repeats: Some(Some(weekly())),
        online: Some(true),
        ..titled("Stand-up")
    };
    done(
        world
            .create(hour(3, 15, 9), says, Telling::Nobody)
            .await
            .unwrap(),
    );
    world.read().await;
    let agreed = plan(&world, Some(&wish())).await;
    assert!(matches!(agreed.losses.online, Some(LinkLoss::Another(_))));
    let without = EventWish {
        online: Some(false),
        ..wish()
    };
    assert_eq!(plan(&world, Some(&without)).await.losses.online, None);
}

/// Exchange that never calls off a day of the new series: the cut is taken back, and says which days would be back.
#[tokio::test]
async fn what_cannot_be_called_off_again_is_not_cut_at_all() {
    let mut world = World::gated(0).await;
    furnish(&mut world).await;
    let before = world.agenda_anew().await;
    let agreed = plan(&world, Some(&wish())).await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let told = world.told();
    // The day is found, and taking it away is refused; taking back the whole new series is not.
    fake.mailbox().write_fails(
        "_2027-04-19",
        1,
        crate::graph::Trouble::Refused(403, "ErrorAccessDenied"),
    );
    let work = work(&world, wish());
    let outcome = world
        .act_from(work, Telling::People, Some(agreed.kept))
        .await;
    assert_eq!(
        outcome.unwrap(),
        EventOutcome::WouldComeBack(vec![key(4, 19, 9)])
    );
    assert_eq!(world.agenda_anew().await, before);
    assert_eq!((world.count(), world.told()), (1, told));
}

/// What somebody does while the new series is being made is not run over: the new one is taken back.
#[tokio::test]
async fn a_change_in_the_middle_of_a_cut_takes_it_back() {
    let mut world = World::gated(0).await;
    furnish(&mut world).await;
    let series = world.shelf.event("Stand-up").event.id.clone();
    let agreed = plan(&world, Some(&wish())).await;
    let work = work(&world, wish());
    let call = world.call(work, Telling::People);
    // Until the new series is made, and its answer lost.
    let mut calls = 0;
    while world.count() < 2 {
        world.fail_after(calls, Mishap::LostAnswer);
        let sent = world.send(&call, Some(&agreed.kept), Attempt::First).await;
        assert!(sent.is_err());
        calls += 1;
    }
    world.rename_elsewhere(&series, "Daily");
    let sent = world.send(&call, Some(&agreed.kept), Attempt::Again).await;
    assert!(
        matches!(sent, Ok(EventOutcome::ChangedElsewhere(_))),
        "{sent:?}"
    );
    assert_eq!(world.count(), 1);
}

/// The mails of a kind about what is called so.
fn mails(world: &World, kind: &str, subject: &str) -> usize {
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let mut mailbox = fake.mailbox();
    let mails = mailbox.calendar().mails.iter();
    mails
        .filter(|mail| mail.kind == kind && mail.subject == subject)
        .count()
}

/// The mails about the new series: invitations and cancellations.
fn heard(world: &World) -> (usize, usize) {
    let of = |kind| mails(world, kind, "Short stand-up");
    (of("invitation"), of("cancellation"))
}

fn never_does(world: &World, part: &str) {
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let trouble = crate::graph::Trouble::Refused(403, "ErrorAccessDenied");
    fake.mailbox().write_fails(part, 99, trouble);
}

fn heal(world: &World) {
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    fake.mailbox().heal();
}

/// Ben is invited to the new series by the time the old one can't be ended: one of the two has to go, or he has all later meetings twice.
#[tokio::test]
async fn an_old_series_that_cannot_end_is_the_only_one_left() {
    let mut world = World::microsoft().await;
    furnish(&mut world).await;
    let before = world.agenda_anew().await;
    let agreed = plan(&world, Some(&wish())).await;
    let series = world.shelf.event("Stand-up").event.id.clone();
    never_does(&world, &format!("/events/{}", series.as_str()));
    let work = work(&world, wish());
    let call = world.call(work, Telling::People);
    let sent = world.send(&call, Some(&agreed.kept), Attempt::First).await;
    let error = sent.unwrap_err();
    // Trying again would invite him once more, and call it off once more.
    assert!(matches!(error, CalendarError::TakenBack(_)), "{error}");
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    assert_eq!((world.count(), heard(&world)), (1, (1, 1)));
    assert_eq!(world.agenda_anew().await, before);
}

/// And the new one can't be deleted either: both are there, which nobody may call refused. Each try finds the one there is.
#[tokio::test]
async fn two_series_that_both_have_to_stay_are_told_as_a_doubt() {
    let mut world = World::microsoft().await;
    furnish(&mut world).await;
    let agreed = plan(&world, Some(&wish())).await;
    let series = world.shelf.event("Stand-up").event.id.clone();
    never_does(&world, &format!("/events/{}", series.as_str()));
    // With people in it, it is deleted by calling it off.
    never_does(&world, "/cancel");
    let work = work(&world, wish());
    let call = world.call(work, Telling::People);
    for attempt in [Attempt::First, Attempt::Again, Attempt::Again] {
        let sent = world.send(&call, Some(&agreed.kept), attempt).await;
        let error = sent.unwrap_err();
        assert!(
            matches!(error, CalendarError::NotSeen),
            "{attempt:?}: {error}"
        );
        assert_eq!((world.count(), heard(&world)), (2, (1, 0)), "{attempt:?}");
    }
    heal(&world);
    let again = world.send(&call, Some(&agreed.kept), Attempt::Again).await;
    assert!(matches!(again, Ok(EventOutcome::Cut { .. })), "{again:?}");
    assert_eq!(world.agenda_anew().await, expected(&world));
    assert_eq!((world.count(), heard(&world)), (2, (1, 0)));
}

/// Any single request is refused, the looks at the called-off days among them; with `stays` the new series can't be deleted from then on.
/// As long as the old series goes on, a plain refusal is told only when it is the only one. Returns how often the new one was taken back after
/// Ben was invited, and how often it stayed.
async fn whatever_is_refused(stays: bool) -> (usize, usize) {
    let (mut taken_back, mut stayed) = (0, 0);
    for request in 0.. {
        let mut world = World::gated(0).await;
        furnish(&mut world).await;
        let agreed = plan(&world, Some(&wish())).await;
        let updates = mails(&world, "update", "Stand-up");
        let work = work(&world, wish());
        let call = world.call(work, Telling::People);
        let before = world.requests();
        world.fail_after(request, Mishap::Denied);
        let sent = world.send_among(&call, &agreed.kept, async |world: &World, step| {
            if stays && step == request + 1 {
                never_does(world, "DELETE");
                never_does(world, "/cancel");
            }
        });
        let sent = sent.await;
        let asked = world.requests() - before;
        world.recover();
        heal(&world);
        let what = format!("{stays}, request {request} of {asked}");
        let has_ended = mails(&world, "update", "Stand-up") > updates;
        match sent {
            Ok(EventOutcome::Cut { .. }) => assert_eq!(world.count(), 2, "{what}"),
            Ok(EventOutcome::WouldComeBack(_)) => assert_eq!(world.count(), 1, "{what}"),
            Ok(other) => panic!("{what}: {other:?}"),
            Err(CalendarError::TakenBack(_)) => {
                assert_eq!((world.count(), heard(&world)), (1, (1, 1)), "{what}");
                taken_back += 1;
            }
            Err(error) => {
                if matches!(error, CalendarError::NotSeen) {
                    assert_eq!(world.count(), 2, "{what}");
                    stayed += 1;
                } else {
                    assert!(has_ended || world.count() == 1, "{what}: {error}");
                }
                let again = world.send(&call, Some(&agreed.kept), Attempt::Again).await;
                assert!(
                    matches!(again, Ok(EventOutcome::Cut { .. })),
                    "{what}: {again:?}"
                );
                assert_eq!(world.agenda_anew().await, expected(&world), "{what}");
                assert_eq!((world.count(), heard(&world)), (2, (1, 0)), "{what}");
            }
        }
        if asked <= request {
            break;
        }
    }
    (taken_back, stayed)
}

#[tokio::test]
async fn whatever_is_refused_in_a_cut_leaves_one_series_or_a_doubt() {
    let (taken_back, stayed) = whatever_is_refused(false).await;
    // The second look at the called-off days, and the end of the old series with the look before it.
    assert!(taken_back >= 3, "{taken_back}");
    // The old one couldn't be looked at.
    assert!(stayed >= 1, "{stayed}");
}

#[tokio::test]
async fn whatever_is_refused_in_a_cut_that_cannot_be_taken_back_is_a_doubt() {
    let (taken_back, stayed) = whatever_is_refused(true).await;
    assert_eq!(taken_back, 0);
    // The first look at the called-off days too.
    assert!(stayed >= 5, "{stayed}");
}

/// Ben has his invitation to the new series, and nobody heard of that: the cut goes on from there, and what was called off stays so.
#[tokio::test]
async fn a_cut_whose_guests_were_invited_unheard_brings_no_day_back() {
    for request in 0..100 {
        let mut world = World::gated(0).await;
        furnish(&mut world).await;
        let agreed = plan(&world, Some(&wish())).await;
        let work = work(&world, wish());
        let call = world.call(work, Telling::People);
        world.cut_after(request, Mishap::LostAnswer);
        let first = world.send(&call, Some(&agreed.kept), Attempt::First).await;
        world.recover();
        if heard(&world).0 == 0 {
            continue;
        }
        assert!(first.is_err(), "its answer was lost");
        let again = world.send(&call, Some(&agreed.kept), Attempt::Again).await;
        assert!(matches!(again, Ok(EventOutcome::Cut { .. })), "{again:?}");
        assert_eq!(world.agenda_anew().await, expected(&world));
        // The old series has mails of its own: a day before the cut may have to be called off once more.
        assert_eq!((world.count(), heard(&world)), (2, (1, 0)));
        return;
    }
    panic!("nobody was ever invited");
}

/// Meetings before the cut that Exchange gives back, and will not have called off again, are named.
#[tokio::test]
async fn an_earlier_day_that_comes_back_for_good_is_named() {
    let mut world = World::gated(0).await;
    furnish(&mut world).await;
    let agreed = plan(&world, Some(&wish())).await;
    if let Fake::Microsoft(fake) = &world.fake {
        let trouble = crate::graph::Trouble::Refused(403, "ErrorAccessDenied");
        fake.mailbox().write_fails("_2027-03-22", 9, trouble);
    }
    let work = work(&world, wish());
    let outcome = world
        .act_from(work, Telling::People, Some(agreed.kept))
        .await;
    let Ok(EventOutcome::Cut {
        since: CutSince::These(since),
        ..
    }) = outcome
    else {
        panic!("{outcome:?}");
    };
    assert_eq!(since.came_back, [key(3, 22, 9)]);
    assert_eq!(world.count(), 2);
}

/// A database from before the cut is put back after it ended, and meanwhile somebody worked with one of the two series: the meetings from
/// the cut on stay whatever is asked, and so does what somebody wrote.
#[tokio::test]
async fn a_cut_that_ended_is_asked_for_from_an_older_database() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Since {
        Nothing,
        FirstRenamed,
        FirstDeleted,
        SecondRenamed,
        SecondDeleted,
        BothRenamed,
    }
    use Since::{BothRenamed, FirstDeleted, FirstRenamed, Nothing, SecondDeleted, SecondRenamed};
    for which in 0..4 {
        for since in [
            Nothing,
            FirstRenamed,
            FirstDeleted,
            SecondRenamed,
            SecondDeleted,
            BothRenamed,
        ] {
            for attempt in [Attempt::First, Attempt::Again] {
                let mut world = World::gated(which).await;
                furnish(&mut world).await;
                let name = format!("{}: {since:?}, {attempt:?}", world.name);
                let agreed = plan(&world, Some(&wish())).await;
                let work = work(&world, wish());
                let call = world.call(work, Telling::People);
                let sent = world.send(&call, Some(&agreed.kept), Attempt::First).await;
                assert!(
                    matches!(sent, Ok(EventOutcome::Cut { .. })),
                    "{name}: {sent:?}"
                );
                world.agenda_anew().await;
                let first = world.shelf.event("Stand-up").event.id.clone();
                let second = world.shelf.event("Short stand-up").event.id.clone();
                if matches!(since, FirstRenamed | BothRenamed) {
                    world.rename_elsewhere(&first, "Daily");
                }
                if matches!(since, SecondRenamed | BothRenamed) {
                    world.rename_elsewhere(&second, "Weekly");
                }
                if since == FirstDeleted {
                    world.delete_elsewhere(&first).await;
                }
                if since == SecondDeleted {
                    world.delete_elsewhere(&second).await;
                }
                let mut attempt = attempt;
                let mut sent = Err(());
                for _ in 0..4 {
                    match world.send(&call, Some(&agreed.kept), attempt).await {
                        Ok(outcome) => {
                            sent = Ok(outcome);
                            break;
                        }
                        Err(_) => attempt = Attempt::Again,
                    }
                }
                let now = world.agenda_anew().await;
                let has = |line: &str| now.iter().any(|one| one.contains(line));
                assert_eq!(
                    has("04-05"),
                    since != SecondDeleted,
                    "{name}: {sent:?} {now:?}"
                );
                assert_eq!(
                    has("03-15"),
                    since != FirstDeleted,
                    "{name}: {sent:?} {now:?}"
                );
                if matches!(since, FirstRenamed | BothRenamed) {
                    assert!(has("Daily"), "{name}: {sent:?} {now:?}");
                }
                if matches!(since, SecondRenamed | BothRenamed) {
                    assert!(has("Weekly"), "{name}: {sent:?} {now:?}");
                }
                let of_the_cut = now.iter().filter(|line| line.contains("04-05"));
                assert!(of_the_cut.count() < 2, "{name}: {sent:?} {now:?}");
            }
        }
    }
}

/// The cut broke off after the new series was made, and then somebody worked with both: neither goes.
#[tokio::test]
async fn a_new_series_somebody_works_with_stays() {
    for which in 0..4 {
        let mut world = World::gated(which).await;
        furnish(&mut world).await;
        let name = world.name;
        let first = world.shelf.event("Stand-up").event.id.clone();
        let agreed = plan(&world, Some(&wish())).await;
        let work = work(&world, wish());
        let call = world.call(work, Telling::People);
        let mut calls = 0;
        while world.count() < 2 {
            world.cut_after(calls, Mishap::LostAnswer);
            let sent = world.send(&call, Some(&agreed.kept), Attempt::First).await;
            assert!(sent.is_err(), "{name}");
            world.recover();
            calls += 1;
        }
        world.agenda_anew().await;
        let second = world.shelf.event("Short stand-up").event.id.clone();
        world.rename_elsewhere(&first, "Daily");
        world.rename_elsewhere(&second, "Weekly");
        let sent = world.send(&call, Some(&agreed.kept), Attempt::Again).await;
        let is_asked = matches!(sent, Ok(EventOutcome::ChangedElsewhere(_)));
        assert!(is_asked, "{name}: {sent:?}");
        let now = world.agenda_anew().await;
        for title in ["Daily", "Weekly"] {
            let is_there = now.iter().any(|line| line.ends_with(title));
            assert!(is_there, "{name}: {now:?}");
        }
    }
}

/// An hour later, all of it.
fn an_hour_later() -> EventWish {
    EventWish {
        time: Some(hour(3, 15, 10)),
        ..EventWish::default()
    }
}

/// The user was shown nothing, or something else than what would go by the time the change is made: nothing is written, and it is named.
#[tokio::test]
async fn a_whole_series_loses_only_what_the_user_was_shown() {
    for is_own_change in [true, false] {
        let mut world = World::microsoft().await;
        let says = EventWish {
            repeats: Some(Some(weekly())),
            ..titled("Stand-up")
        };
        let made = world.create(hour(3, 15, 9), says, Telling::Nobody).await;
        done(made.unwrap());
        world.read().await;
        let mut agreed = WholeLosses::default();
        let whole = |world: &World, agreed: &WholeLosses| EventWork::Change {
            seen: world.seen("Stand-up", None),
            wish: Box::new(an_hour_later()),
            loses: Box::new(agreed.clone()),
        };
        for step in 0..2 {
            let start = world.plan_whole("Stand-up", &an_hour_later()).await;
            assert_eq!(start.unwrap(), WholeStart::Ready(agreed.clone()));
            let known = world.shelf.clone();
            if step == 0 {
                let seen = world.seen("Stand-up", Some(key(3, 29, 9)));
                let changed = world.change(seen, titled("Theirs"), Telling::Nobody).await;
                done(changed.unwrap());
            } else {
                let seen = world.seen("Stand-up", Some(key(4, 5, 9)));
                done(world.delete(seen, Telling::Nobody).await.unwrap());
            }
            if !is_own_change {
                world.shelf = known;
            }
            let writes = world.writes();
            let outcome = world.act(whole(&world, &agreed), Telling::Nobody).await;
            let Ok(EventOutcome::WouldLose(news)) = outcome else {
                panic!("own {is_own_change}, {step}: {outcome:?}")
            };
            assert_eq!(world.writes(), writes);
            assert_eq!(news.len(), step + 1, "{news:?}");
            let shown = world.agenda_anew().await;
            assert!(shown.iter().any(|line| line.contains("Theirs")));
            let start = world.plan_whole("Stand-up", &an_hour_later()).await;
            let WholeStart::Ready(losses) = start.unwrap() else {
                panic!("it is as the user sees it")
            };
            assert_eq!(losses.changed.len() + losses.called_off.len(), step + 1);
            agreed = losses;
        }
        // Another title takes nothing, and asks nothing.
        let seen = world.seen("Stand-up", None);
        done(
            world
                .change(seen, titled("Stand-up 2"), Telling::Nobody)
                .await
                .unwrap(),
        );
        let seen = world.seen("Stand-up 2", None);
        done(
            world
                .change(seen, titled("Stand-up"), Telling::Nobody)
                .await
                .unwrap(),
        );
        // As it was shown, it goes.
        done(
            world
                .act(whole(&world, &agreed), Telling::Nobody)
                .await
                .unwrap(),
        );
        let shown = world.agenda_anew().await;
        assert!(
            !shown.iter().any(|line| line.contains("Theirs")),
            "{shown:?}"
        );
        // What was agreed to and is there no more is no question.
        done(
            world
                .act(
                    EventWork::Change {
                        seen: world.seen("Stand-up", None),
                        wish: Box::new(EventWish {
                            time: Some(hour(3, 15, 11)),
                            ..EventWish::default()
                        }),
                        loses: Box::new(agreed),
                    },
                    Telling::Nobody,
                )
                .await
                .unwrap(),
        );
    }
}

/// The other servers keep what differs, also when it was changed after the user had been told that nothing goes.
#[tokio::test]
async fn elsewhere_a_whole_series_keeps_what_differs() {
    for mut world in World::all().await {
        if world.is_microsoft() {
            continue;
        }
        let says = EventWish {
            repeats: Some(Some(weekly())),
            ..titled("Stand-up")
        };
        let made = world.create(hour(3, 15, 9), says, Telling::Nobody).await;
        done(made.unwrap());
        world.read().await;
        let start = world.plan_whole("Stand-up", &an_hour_later()).await;
        assert_eq!(start.unwrap(), WholeStart::Ready(WholeLosses::default()));
        let known = world.shelf.clone();
        let seen = world.seen("Stand-up", Some(key(3, 29, 9)));
        done(
            world
                .change(seen, titled("Theirs"), Telling::Nobody)
                .await
                .unwrap(),
        );
        world.shelf = known;
        for _ in 0..3 {
            let seen = world.seen("Stand-up", None);
            let outcome = world.change(seen, an_hour_later(), Telling::Nobody).await;
            // A file that is another one is read again first.
            if matches!(outcome.unwrap(), EventOutcome::Done(_)) {
                break;
            }
        }
        let shown = world.agenda_anew().await;
        let is_there = |words: &str| shown.iter().any(|line| line.contains(words));
        assert!(is_there("Theirs"), "{}: {shown:?}", world.name);
        assert!(is_there("10:00 Stand-up"), "{}: {shown:?}", world.name);
    }
}
