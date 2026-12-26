//! "This one and all later ones" at each of them: what is lost is said before, what was called off stays called off, nothing
//! is ever missing or there twice, and people hear of it once, whichever call fails.

use my_mail_dav::fake::Fault as DavFault;
use my_mail_google::fake::{ADDRESS, Fault as GoogleFault};
use my_mail_model::{
    CutPart, CutPlan, CutSince, CutStart, EventCall, EventField, EventOutcome, EventSeen,
    EventWish, EventWork, Kept, LinkLoss, NewItemKey, OccurrenceKey, RemoteId, RepeatEnd, RepeatOn,
    RepeatRule, Telling, Weekday, WholeLosses, WholeStart,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};

use crate::world::{BEN, Fake, Mishap, World, at, day, done, hour, key};
use crate::{ben, titled, weekly, with_series};

fn cut_at() -> OccurrenceKey {
    key(4, 5, 9)
}

/// What [`furnish`] leaves.
const FURNISHED: [&str; 4] = [
    "03-15 09:00 Stand-up",
    "03-29 09:00 Long stand-up",
    "04-05 09:00 Stand-up",
    "04-12 11:00 Stand-up",
];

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
    assert_eq!(world.agenda_anew().await, FURNISHED, "{}", world.name);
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

/// What the calendar shows afterwards. A file keeps what differs, here the time of the 12 April, and takes the wish for the rest.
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
            "04-12 11:00 Short stand-up"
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

/// In a file a meeting that differs names its guests itself: whoever is uninvited from now on is in none of them.
#[tokio::test]
async fn who_is_uninvited_is_in_no_meeting_that_differs() {
    for schedules in [false, true] {
        for is_cut in [false, true] {
            let mut world = World::dav(schedules).await;
            furnish(&mut world).await;
            let id = world.shelf.event("Stand-up").event.id.clone();
            let alone = EventWish {
                people: Some(Vec::new()),
                ..titled("Focus time")
            };
            let name = if is_cut {
                let cut = world.cut("Stand-up", cut_at(), alone, Telling::People);
                assert!(matches!(cut.await.unwrap(), EventOutcome::Cut { .. }));
                world.agenda_anew().await;
                file_of(&world.shelf.event("Focus time").event.id).to_owned()
            } else {
                let seen = world.seen("Stand-up", None);
                done(world.change(seen, alone, Telling::People).await.unwrap());
                file_of(&id).to_owned()
            };
            let Fake::Dav(fake) = &world.fake else {
                unreachable!()
            };
            let text = fake.text("work", &name).unwrap().replace("\r\n ", "");
            assert!(!text.contains(BEN), "{} {is_cut}: {text}", world.name);
            let now = world.agenda_anew().await;
            let expected = if is_cut {
                [
                    "03-15 09:00 Stand-up",
                    "03-29 09:00 Long stand-up",
                    "04-05 09:00 Focus time",
                    "04-12 11:00 Focus time",
                ]
            } else {
                [
                    "03-15 09:00 Focus time",
                    "03-29 09:00 Long stand-up",
                    "04-05 09:00 Focus time",
                    "04-12 11:00 Focus time",
                ]
            };
            assert_eq!(now, expected, "{} {is_cut}", world.name);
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
        EventOutcome::WouldComeBack(vec![key(4, 19, 9)]).after_taking_back()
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
    let Ok(EventOutcome::TakenBack(inner)) = sent else {
        panic!("{sent:?}")
    };
    assert!(
        matches!(*inner, EventOutcome::ChangedElsewhere(_)),
        "{inner:?}"
    );
    assert_eq!(world.count(), 1);
}

/// A cut that was agreed to, on its way: it can be sent again and again.
struct Cutting {
    world: World,
    call: EventCall,
    kept: Kept,
    /// The old series before it, as [`Cutting::old_now`] says it.
    old: String,
    /// How often people were told of something before it, at a server of one's own.
    told: usize,
    /// What Ben heard of new series under keys before this one, at Google.
    earlier: (usize, usize),
}

impl Cutting {
    async fn new(mut world: World) -> Self {
        furnish(&mut world).await;
        let kept = plan(&world, Some(&wish())).await.kept;
        let work = work(&world, wish());
        Self::of(world, kept, work)
    }

    /// The later meetings are deleted, and no others come in their place.
    async fn ending(mut world: World) -> Self {
        furnish(&mut world).await;
        let kept = plan(&world, None).await.kept;
        let seen = world.seen("Stand-up", Some(cut_at()));
        Self::of(world, kept, EventWork::End { seen })
    }

    fn of(mut world: World, kept: Kept, work: EventWork) -> Self {
        let call = world.call(work, Telling::People);
        let told = world.told();
        let mut cutting = Self {
            world,
            call,
            kept,
            old: String::new(),
            told,
            earlier: (0, 0),
        };
        cutting.old = cutting.old_now();
        cutting
    }

    async fn send(&self, attempt: Attempt) -> Result<EventOutcome, CalendarError> {
        self.world.send(&self.call, Some(&self.kept), attempt).await
    }

    /// What the store does when the user has a cut tried again whose new series was taken back.
    fn under_a_new_key(&mut self) {
        if matches!(self.world.fake, Fake::Google(_)) {
            self.earlier = self.heard();
        }
        let key = NewItemKey::random(at("2027-03-01T08:05:00Z"));
        self.call = self.call.cut_under(key).unwrap();
    }

    /// Asked for once more under the same key, it says that nothing of it is there and that this key makes nothing any more.
    async fn is_used_up(&self) -> bool {
        match self.send(Attempt::Again).await {
            Err(CalendarError::TakenBack(why)) => why.refusal() == Some(Refusal::UsedUp),
            _ => false,
        }
    }

    /// Something of the old series that is another one once it ended.
    fn old_now(&self) -> String {
        let (EventWork::Cut { seen, .. } | EventWork::End { seen }) = &self.call.work else {
            unreachable!()
        };
        match &self.world.fake {
            // An update goes out when it ends.
            Fake::Microsoft(_) => mails(&self.world, "update", "Stand-up").to_string(),
            Fake::Google(fake) => {
                let event = fake.event(ADDRESS, seen.id.as_str()).unwrap();
                event["recurrence"].to_string()
            }
            Fake::Dav(fake) => fake.text("work", file_of(&seen.id)).unwrap(),
        }
    }

    fn has_ended(&self) -> bool {
        self.old_now() != self.old
    }

    /// How often Ben was invited to the new series, and how often it was called off for him.
    fn heard(&self) -> (usize, usize) {
        match &self.world.fake {
            Fake::Microsoft(_) => {
                let of = |kind| mails(&self.world, kind, "Short stand-up");
                (of("invitation"), of("cancellation"))
            }
            Fake::Google(fake) => {
                let EventWork::Cut { key, .. } = &self.call.work else {
                    unreachable!()
                };
                let id = key.id();
                let said = |method: &str| {
                    let mut asked = fake.asked().into_iter();
                    asked.any(|asked| {
                        asked.line.starts_with(method)
                            && asked.line.contains("sendUpdates=all")
                            && (asked.line.contains(&id) || asked.body["id"] == id)
                    })
                };
                // Google takes an id once and never again, so what is there says how often.
                let made = fake.event(ADDRESS, &id);
                let is_gone = made
                    .as_ref()
                    .is_some_and(|event| event["status"] == "cancelled");
                assert!(made.is_none() || said("POST"));
                assert!(!is_gone || said("DELETE"));
                (
                    self.earlier.0 + usize::from(made.is_some()),
                    self.earlier.1 + usize::from(is_gone),
                )
            }
            Fake::Dav(fake) => {
                let told = fake.told().split_off(self.told);
                let of = |kind: &str| told.iter().filter(|line| line.starts_with(kind)).count();
                // One more hears that the old one ended.
                (
                    of("REQUEST") - usize::from(of("REQUEST") > 0 && self.has_ended()),
                    of("CANCEL"),
                )
            }
        }
    }

    /// The server never lets the old series end.
    fn never_ends(&self) {
        let (EventWork::Cut { seen, .. } | EventWork::End { seen }) = &self.call.work else {
            unreachable!()
        };
        match &self.world.fake {
            Fake::Microsoft(_) => {
                never_does(&self.world, &format!("/events/{}", seen.id.as_str()));
            }
            Fake::Google(fake) => {
                fake.fail("PATCH", 99, GoogleFault::status(403, "forbidden"));
            }
            Fake::Dav(fake) => {
                fake.fail("PUT", file_of(&seen.id), DavFault::status(507), 99);
            }
        }
    }

    /// Nor lets it the new one go, once it has people in it.
    fn never_goes(&self) {
        match &self.world.fake {
            // It is deleted by calling it off.
            Fake::Microsoft(_) => never_does(&self.world, "/cancel"),
            Fake::Google(fake) => {
                fake.fail("DELETE", 99, GoogleFault::status(403, "forbidden"));
            }
            Fake::Dav(fake) => fake.fail("DELETE", "work", DavFault::status(403), 99),
        }
    }

    fn heal(&self) {
        match &self.world.fake {
            Fake::Microsoft(fake) => fake.mailbox().heal(),
            Fake::Google(fake) => fake.mend(),
            Fake::Dav(fake) => fake.recover(),
        }
    }
}

/// The name of an event's file at a server of one's own.
fn file_of(id: &RemoteId) -> &str {
    id.as_str().rsplit('/').next().unwrap()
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

fn never_does(world: &World, part: &str) {
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let trouble = crate::graph::Trouble::Refused(403, "ErrorAccessDenied");
    fake.mailbox().write_fails(part, 99, trouble);
}

/// Ben is invited to the new series by the time the old one can't be ended: one of the two has to go, or he has all later meetings twice. The
/// whole story: refused, taken back, tried again by the user, done once.
#[tokio::test]
async fn an_old_series_that_cannot_end_is_the_only_one_left_until_the_cut_is_made_anew() {
    for world in World::all().await {
        let name = world.name;
        let mut cutting = Cutting::new(world).await;
        cutting.never_ends();
        let error = cutting.send(Attempt::First).await.unwrap_err();
        let is_file = matches!(cutting.world.fake, Fake::Dav(_));
        let kind = if is_file {
            ErrorKind::QuotaExceeded
        } else {
            ErrorKind::AccessDenied
        };
        assert_eq!(error.kind(), kind, "{name}: {error}");
        // Trying again would invite him once more, and call it off once more. Where my-mail writes to him itself he heard of nothing yet.
        let is_taken_back = matches!(error, CalendarError::TakenBack(_));
        assert_eq!(is_taken_back, name != "a plain server", "{name}: {error}");
        let heard = usize::from(is_taken_back);
        assert_eq!(cutting.heard(), (heard, heard), "{name}");
        assert!(!cutting.has_ended(), "{name}");
        assert_eq!(cutting.world.count(), 1, "{name}");
        assert_eq!(cutting.world.agenda_anew().await, FURNISHED, "{name}");

        // The server lets it now. Under the same key Google never does: that is no change by somebody else, however often it is asked.
        cutting.heal();
        if matches!(cutting.world.fake, Fake::Google(_)) {
            for _ in 0..2 {
                assert!(cutting.is_used_up().await);
            }
            assert_eq!((cutting.world.count(), cutting.heard()), (1, (1, 1)));
        }
        // The user has it tried again: the store gives it another key, wherever it was taken back.
        if is_taken_back {
            cutting.under_a_new_key();
        }
        for _ in 0..2 {
            let again = cutting.send(Attempt::Again).await;
            assert!(
                matches!(again, Ok(EventOutcome::Cut { .. })),
                "{name}: {again:?}"
            );
            let there = (cutting.world.count(), cutting.heard());
            assert_eq!(there, (2, (2 * heard, heard)), "{name}");
        }
        let agenda = cutting.world.agenda_anew().await;
        assert_eq!(agenda, expected(&cutting.world), "{name}");
    }
}

/// The new series was deleted again, and nobody heard of that: the answer was lost, and my-mail stopped right after it. The next try makes the
/// cut, once: at Google under another key, and to a guest of a server of one's own as a later version than what was called off.
#[tokio::test]
async fn a_series_that_was_taken_back_unheard_is_made_once_more() {
    for which in 0..3 {
        let mut is_seen = false;
        for request in 0..100 {
            let mut cutting = Cutting::new(World::gated(which).await).await;
            cutting.never_ends();
            cutting.world.cut_after(request, Mishap::LostAnswer);
            let first = cutting.send(Attempt::First).await;
            cutting.world.recover();
            cutting.heal();
            if cutting.heard() != (1, 1) || cutting.world.count() != 1 {
                continue;
            }
            is_seen = true;
            let what = format!("{}, request {request}", cutting.world.name);
            assert!(
                !matches!(first, Err(CalendarError::TakenBack(_)) | Ok(_)),
                "{what}: {first:?}"
            );
            if which == 1 {
                assert!(cutting.is_used_up().await, "{what}");
                cutting.under_a_new_key();
            }
            let again = cutting.send(Attempt::Again).await;
            assert!(
                matches!(again, Ok(EventOutcome::Cut { .. })),
                "{what}: {again:?}"
            );
            let there = (cutting.world.count(), cutting.heard());
            assert_eq!(there, (2, (2, 1)), "{what}");
            let agenda = cutting.world.agenda_anew().await;
            assert_eq!(agenda, expected(&cutting.world), "{what}");
            if let Fake::Dav(fake) = &cutting.world.fake {
                let made = &cutting.world.shelf.event("Short stand-up").event.id;
                let text = fake.text("work", file_of(made)).unwrap();
                assert!(text.contains("\r\nSEQUENCE:2\r\n"), "{what}: {text}");
            }
            break;
        }
        assert!(is_seen, "{which}: it was never taken back unheard");
    }
}

/// Somebody changes or deletes the old series while the cut is on its way, and the new one can't be deleted: both may be there, which is a doubt
/// and no plain refusal. Once it can, it goes, and that is said.
#[tokio::test]
async fn a_new_series_that_cannot_go_after_somebody_else_was_faster_is_a_doubt() {
    for which in [0, 1] {
        for is_deleted in [false, true] {
            let mut cutting = Cutting::new(World::gated(which).await).await;
            let what = format!("{}, {is_deleted}", cutting.world.name);
            let id = cutting.call.work.seen().unwrap().id.clone();
            let mut is_over = false;
            let sent = cutting
                .world
                .send_among(&cutting.call, &cutting.kept, async |world: &World, _| {
                    if world.count() < 2 || is_over {
                        return;
                    }
                    is_over = true;
                    if is_deleted {
                        world.delete_elsewhere(&id).await;
                    } else {
                        world.rename_elsewhere(&id, "Daily");
                    }
                    if world.is_microsoft() {
                        // Nobody may be invited yet.
                        never_does(world, "DELETE");
                    }
                    cutting.never_goes();
                })
                .await;
            assert!(
                matches!(sent, Err(CalendarError::NotSeen)),
                "{what}: {sent:?}"
            );
            let left = if is_deleted { 1 } else { 2 };
            assert_eq!(cutting.world.count(), left, "{what}");
            cutting.heal();
            let again = cutting.send(Attempt::Again).await;
            assert_eq!(cutting.world.count(), 1, "{what}: {again:?}");
            if is_deleted {
                // Nobody knows any more whether it had ended before: what is there stays.
                let now = cutting.world.agenda_anew().await;
                assert!(now.iter().any(|line| line.contains("04-05")), "{what}");
                continue;
            }
            let Ok(EventOutcome::TakenBack(inner)) = again else {
                panic!("{what}: {again:?}")
            };
            assert!(
                matches!(*inner, EventOutcome::ChangedElsewhere(_)),
                "{what}: {inner:?}"
            );
        }
    }
}

/// And the new one can't be deleted either: both are there, which nobody may call refused. Each try finds the one there is.
#[tokio::test]
async fn two_series_that_both_have_to_stay_are_told_as_a_doubt() {
    for world in World::all().await {
        let name = world.name;
        let mut cutting = Cutting::new(world).await;
        cutting.never_ends();
        cutting.never_goes();
        let heard = (usize::from(name != "a plain server"), 0);
        for attempt in [Attempt::First, Attempt::Again, Attempt::Again] {
            let error = cutting.send(attempt).await.unwrap_err();
            assert!(
                matches!(error, CalendarError::NotSeen),
                "{name}, {attempt:?}: {error}"
            );
            let there = (cutting.world.count(), cutting.heard());
            assert_eq!(there, (2, heard), "{name}, {attempt:?}");
        }
        cutting.heal();
        let again = cutting.send(Attempt::Again).await;
        assert!(
            matches!(again, Ok(EventOutcome::Cut { .. })),
            "{name}: {again:?}"
        );
        let agenda = cutting.world.agenda_anew().await;
        assert_eq!(agenda, expected(&cutting.world), "{name}");
        let there = (cutting.world.count(), cutting.heard());
        assert_eq!(there, (2, heard), "{name}");
    }
}

/// An answer that was lost is no refusal, whatever is refused after it: the old series may have ended, and then the new one is all there is.
#[tokio::test]
async fn an_end_nobody_heard_of_keeps_the_new_series() {
    for which in 0..4 {
        for request in 0.. {
            let mut cutting = Cutting::new(World::gated(which).await).await;
            let before = cutting.world.requests();
            cutting.world.cut_after(request, Mishap::LostAnswer);
            let first = cutting.send(Attempt::First).await;
            let asked = cutting.world.requests() - before;
            cutting.world.recover();
            let what = format!("{}, request {request}", cutting.world.name);
            if !cutting.has_ended() {
                assert!(first.is_err() && asked > request, "{what}: {first:?}");
                continue;
            }
            // From now on it is the same refusal each time, for whatever is written.
            cutting.never_ends();
            cutting.never_goes();
            let again = cutting.send(Attempt::Again).await;
            cutting.heal();
            assert_eq!(cutting.world.count(), 2, "{what}: {again:?}");
            assert!(
                !matches!(again, Err(CalendarError::TakenBack(_))),
                "{what}: {again:?}"
            );
            let last = cutting.send(Attempt::Again).await;
            assert!(
                matches!(last, Ok(EventOutcome::Cut { .. })),
                "{what}: {last:?}"
            );
            let agenda = cutting.world.agenda_anew().await;
            assert_eq!(agenda, expected(&cutting.world), "{what}");
            assert_eq!(cutting.heard().1, 0, "{what}: nothing was called off");
            break;
        }
    }
}

/// Any single request is refused, the looks at the called-off days among them; with `stays` the new series can't be deleted from then on.
/// As long as the old series goes on, a plain refusal is told only when it is the only one. Where it was taken back it is made anew under another
/// key. Returns how often that was after Ben was invited, and how often the new one stayed.
async fn whatever_is_refused(which: usize, stays: bool) -> (usize, usize) {
    let (mut taken_back, mut stayed) = (0, 0);
    for request in 0.. {
        let mut cutting = Cutting::new(World::gated(which).await).await;
        let before = cutting.world.requests();
        cutting.world.fail_after(request, Mishap::Denied);
        let is_file = matches!(cutting.world.fake, Fake::Dav(_));
        let sent = if is_file {
            if stays {
                // Nothing else is deleted there in a cut.
                cutting.never_goes();
            }
            cutting.send(Attempt::First).await
        } else {
            let (call, kept) = (&cutting.call, &cutting.kept);
            let sent = cutting
                .world
                .send_among(call, kept, async |world: &World, step| {
                    if stays && step == request + 1 {
                        if world.is_microsoft() {
                            // Nobody may be invited yet.
                            never_does(world, "DELETE");
                        }
                        cutting.never_goes();
                    }
                });
            sent.await
        };
        let asked = cutting.world.requests() - before;
        cutting.world.recover();
        cutting.heal();
        let what = format!(
            "{}, {stays}, request {request} of {asked}",
            cutting.world.name
        );
        let count = cutting.world.count();
        match sent {
            Ok(EventOutcome::Cut { .. }) => assert_eq!(count, 2, "{what}"),
            Ok(EventOutcome::TakenBack(inner))
                if which == 0 && matches!(*inner, EventOutcome::WouldComeBack(_)) =>
            {
                assert_eq!(count, 1, "{what}");
            }
            Ok(other) => panic!("{what}: {other:?}"),
            Err(CalendarError::TakenBack(_)) => {
                let heard = cutting.heard();
                assert_eq!(count, 1, "{what}");
                assert_eq!(heard.0, heard.1, "{what}: who was invited is not any more");
                taken_back += heard.0;
                cutting.under_a_new_key();
                let again = cutting.send(Attempt::Again).await;
                assert!(
                    matches!(again, Ok(EventOutcome::Cut { .. })),
                    "{what}: {again:?}"
                );
                let there = (cutting.world.count(), cutting.heard());
                assert_eq!(there, (2, (heard.0 + 1, heard.1)), "{what}");
            }
            Err(error) => {
                if matches!(error, CalendarError::NotSeen) {
                    assert_eq!(count, 2, "{what}");
                    stayed += 1;
                } else {
                    assert!(cutting.has_ended() || count == 1, "{what}: {error}");
                }
                let again = cutting.send(Attempt::Again).await;
                assert!(
                    matches!(again, Ok(EventOutcome::Cut { .. })),
                    "{what}: {again:?}"
                );
                let agenda = cutting.world.agenda_anew().await;
                assert_eq!(agenda, expected(&cutting.world), "{what}");
                let there = (cutting.world.count(), cutting.heard());
                assert_eq!(there, (2, (1, 0)), "{what}");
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
    let (taken_back, stayed) = whatever_is_refused(0, false).await;
    // The second look at the called-off days, and the end of the old series with the look before it.
    assert!(taken_back >= 3, "{taken_back}");
    // The old one couldn't be looked at.
    assert!(stayed >= 1, "{stayed}");
}

#[tokio::test]
async fn whatever_is_refused_in_a_cut_that_cannot_be_taken_back_is_a_doubt() {
    let (taken_back, stayed) = whatever_is_refused(0, true).await;
    assert_eq!(taken_back, 0);
    // The first look at the called-off days too.
    assert!(stayed >= 5, "{stayed}");
}

#[tokio::test]
async fn whatever_google_refuses_in_a_cut_leaves_one_series_or_a_doubt() {
    let (taken_back, stayed) = whatever_is_refused(1, false).await;
    // The end of the old series, and the look before it.
    assert!(taken_back >= 2, "{taken_back}");
    // It ended, and what differed in it couldn't be looked at any more.
    assert!(stayed >= 1, "{stayed}");
    let (taken_back, stayed) = whatever_is_refused(1, true).await;
    assert_eq!(taken_back, 0);
    assert!(stayed >= 3, "{stayed}");
}

#[tokio::test]
async fn whatever_a_scheduling_server_refuses_in_a_cut_leaves_one_series_or_a_doubt() {
    let (taken_back, stayed) = whatever_is_refused(2, false).await;
    assert_eq!((taken_back, stayed), (1, 0), "the end of the old series");
    let (taken_back, stayed) = whatever_is_refused(2, true).await;
    assert_eq!((taken_back, stayed), (0, 1));
}

/// Any single request of deleting the later meetings is refused, at Microsoft and at Google. As long as the series goes on that is a refusal;
/// once it has ended it is a doubt, and the next try finds the end and does what is left.
#[tokio::test]
async fn whatever_is_refused_after_a_series_ended_is_a_doubt() {
    for which in 0..2 {
        let (mut refused, mut doubted) = (0, 0);
        for request in 0.. {
            let mut cutting = Cutting::ending(World::gated(which).await).await;
            let before = cutting.world.requests();
            cutting.world.fail_after(request, Mishap::Denied);
            let sent = cutting.send(Attempt::First).await;
            let asked = cutting.world.requests() - before;
            cutting.world.recover();
            let what = format!("{}, request {request} of {asked}", cutting.world.name);
            match sent {
                Ok(EventOutcome::Done(_) | EventOutcome::Cut { .. }) => {
                    assert!(cutting.has_ended(), "{what}");
                }
                Err(CalendarError::NotSeen) => {
                    assert!(cutting.has_ended(), "{what}");
                    doubted += 1;
                }
                Err(error) => {
                    assert_eq!(error.kind(), ErrorKind::AccessDenied, "{what}: {error}");
                    assert!(!cutting.has_ended(), "{what}: {error}");
                    refused += 1;
                }
                Ok(other) => panic!("{what}: {other:?}"),
            }
            let again = cutting.send(Attempt::Again).await;
            assert!(
                matches!(again, Ok(EventOutcome::Done(_) | EventOutcome::Cut { .. })),
                "{what}: {again:?}"
            );
            let agenda = cutting.world.agenda_anew().await;
            assert_eq!((agenda.len(), cutting.world.count()), (2, 1), "{what}");
            if asked <= request {
                break;
            }
        }
        // Before it ended the look and the end itself, and afterwards what became of the meetings that differed.
        assert!(
            refused >= 2 && doubted >= 1,
            "{which}: {refused}, {doubted}"
        );
    }
}

/// The series ended, and nobody heard of that. Whatever is refused when it is asked for once more, nobody may call it refused.
#[tokio::test]
async fn an_end_that_may_be_done_is_never_a_plain_refusal() {
    for which in 0..2 {
        let mut doubted = 0;
        for request in 0.. {
            let cutting = Cutting::ending(World::gated(which).await).await;
            cutting.send(Attempt::First).await.unwrap();
            assert!(cutting.has_ended());
            let before = cutting.world.requests();
            cutting.world.fail_after(request, Mishap::Denied);
            let again = cutting.send(Attempt::Again).await;
            let asked = cutting.world.requests() - before;
            cutting.world.recover();
            let what = format!("{}, request {request} of {asked}", cutting.world.name);
            match again {
                Ok(EventOutcome::Done(_) | EventOutcome::Cut { .. }) => {}
                Err(CalendarError::NotSeen) => doubted += 1,
                other => panic!("{what}: {other:?}"),
            }
            if asked <= request {
                break;
            }
        }
        assert!(doubted >= 1, "{which}");
    }
}

/// The server never lets the series end, and an earlier try was lost: it is seen to go on, so that is a refusal.
#[tokio::test]
async fn an_end_that_is_seen_not_to_be_done_is_a_refusal() {
    for which in 0..2 {
        let mut cutting = Cutting::ending(World::gated(which).await).await;
        cutting.never_ends();
        for attempt in [Attempt::First, Attempt::Again] {
            let error = cutting.send(attempt).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::AccessDenied, "{which}: {error}");
            assert!(!matches!(error, CalendarError::NotSeen), "{which}: {error}");
        }
        assert!(!cutting.has_ended());
        assert_eq!(cutting.world.agenda_anew().await, FURNISHED);
    }
}

/// The new series of an earlier try is there. Whatever is refused when the cut is asked for once more, that is no plain refusal of it.
#[tokio::test]
async fn a_cut_that_was_made_is_never_a_plain_refusal() {
    for which in 0..2 {
        for request in 0.. {
            let cutting = Cutting::new(World::gated(which).await).await;
            cutting.send(Attempt::First).await.unwrap();
            let before = cutting.world.requests();
            cutting.world.fail_after(request, Mishap::Denied);
            let again = cutting.send(Attempt::Again).await;
            let asked = cutting.world.requests() - before;
            cutting.world.recover();
            let what = format!("{}, request {request} of {asked}", cutting.world.name);
            assert!(
                matches!(
                    again,
                    Ok(EventOutcome::Cut { .. }) | Err(CalendarError::NotSeen)
                ),
                "{what}: {again:?}"
            );
            assert_eq!(cutting.world.count(), 2, "{what}");
            if asked <= request {
                break;
            }
        }
    }
}

/// Ben has his invitation to the new series, and nobody heard of that: the cut goes on from there, and what was called off stays so.
#[tokio::test]
async fn a_cut_whose_guests_were_invited_unheard_brings_no_day_back() {
    for request in 0..100 {
        let mut cutting = Cutting::new(World::gated(0).await).await;
        cutting.world.cut_after(request, Mishap::LostAnswer);
        let first = cutting.send(Attempt::First).await;
        cutting.world.recover();
        if cutting.heard().0 == 0 {
            continue;
        }
        assert!(first.is_err(), "its answer was lost");
        let again = cutting.send(Attempt::Again).await;
        assert!(matches!(again, Ok(EventOutcome::Cut { .. })), "{again:?}");
        let agenda = cutting.world.agenda_anew().await;
        assert_eq!(agenda, expected(&cutting.world));
        // The old series has mails of its own: a day before the cut may have to be called off once more.
        assert_eq!((cutting.world.count(), cutting.heard()), (2, (1, 0)));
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

/// Exchange that brings one called-off day back each time another is seen to: the ones named are those that are back in the end, and not all
/// it ever gave back.
#[tokio::test]
async fn only_the_days_that_are_back_in_the_end_are_named() {
    let days = [22, 29].map(|day| (3, day)).into_iter().chain([(4, 5)]);
    let days: Vec<(u8, u8)> = days.collect();
    let back = |(month, day): (u8, u8)| my_mail_graph::CalendarDate::new(2027, month, day).unwrap();
    let (first, second, third) = (back(days[0]), back(days[1]), back(days[2]));
    // As the rule changes, all three are back. They are called off, and with the last of them the first comes back, and so on. How often my-mail
    // looks is four times, so the last one here is what is left.
    let round = [None, None, Some(first), Some(second), Some(third)];
    for (last, named) in [(Some(first), vec![key(3, 22, 9)]), (None, Vec::new())] {
        let mut world = World::microsoft().await;
        with_series(&mut world).await;
        for &(month, day) in &days {
            let seen = world.seen("Stand-up", Some(key(month, day, 9)));
            done(world.delete(seen, Telling::Nobody).await.unwrap());
        }
        world.read().await;
        if let Fake::Microsoft(fake) = &world.fake {
            let mut mailbox = fake.mailbox();
            mailbox.calendar().gives_back(&round);
            mailbox.calendar().gives_back(&[last]);
        }
        let wish = titled("Short stand-up");
        let outcome = world
            .cut("Stand-up", key(4, 12, 9), wish, Telling::Nobody)
            .await;
        let Ok(EventOutcome::Cut { since, .. }) = outcome else {
            panic!("{outcome:?}");
        };
        let came_back = match since {
            CutSince::Nothing => Vec::new(),
            CutSince::These(since) => since.came_back,
            CutSince::CannotTell => panic!("both were seen"),
        };
        assert_eq!(came_back, named);
        // What is said is what the calendar shows.
        let mut agenda = vec!["03-15 09:00 Stand-up"];
        agenda.extend((!named.is_empty()).then_some("03-22 09:00 Stand-up"));
        agenda.extend(["04-12 09:00 Short stand-up", "04-19 09:00 Short stand-up"]);
        assert_eq!(world.agenda_anew().await, agenda);
    }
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
