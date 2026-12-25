//! What is shown while a change waits is what the server says once it is done: each is counted out first, then really made at
//! every one of them, and read again.

use my_mail_model::{
    Clock, Counting, EventTime, EventWish, EventWork, NewItemKey, OccurrenceTime, RepeatEnd,
    RepeatOn, RepeatRule, Telling, WaitingWork, Weekday,
};
use my_mail_provider::calendar::{Occurrences, Refusal, Span};

use crate::world::{BERLIN, World, at, day, done, hour, key, spring, titled};
use crate::{weekly, with_series};

/// When things begin, in Berlin.
fn starts(found: &Occurrences) -> Vec<String> {
    let mut all: Vec<_> = found
        .rows
        .iter()
        .map(|row| match row.time {
            OccurrenceTime::Timed(from, _) => {
                let from = jiff::Timestamp::from_millisecond(from.unix_millis()).unwrap();
                let from = from.in_tz(BERLIN).unwrap();
                from.strftime("%m-%d %H:%M").to_string()
            }
            OccurrenceTime::AllDay(first, _) => {
                let (_, month, day) = first.date();
                format!("{month:02}-{day:02} all day")
            }
        })
        .collect();
    all.sort();
    all
}

/// The same of what the calendar shows, whatever it is called.
fn agenda(world: &World) -> Vec<String> {
    let lines = world.agenda();
    let titles = [" Stand-up", " Short"];
    lines
        .iter()
        .map(|line| {
            let mut titles = titles.iter();
            let found = titles.find_map(|title| line.strip_suffix(title));
            found.unwrap_or(line).to_owned()
        })
        .collect()
}

fn following(works: Vec<EventWork>, is_followed: bool) -> Vec<WaitingWork> {
    let waiting = works.into_iter().map(|work| WaitingWork {
        is_followed: is_followed && matches!(work, EventWork::Cut { .. }),
        work,
    });
    waiting.collect()
}

/// What is shown while all of this waits: of the old series, or of the one each cut in it begins.
fn waiting(world: &World, works: Vec<EventWork>, is_followed: bool) -> Vec<String> {
    let counting = Counting::Series {
        event: Box::new(world.shelf.event("Stand-up").clone()),
        waiting: following(works, is_followed),
    };
    let found = world.client.counted(&counting, spring()).unwrap();
    assert!(!found.is_cut, "{}", world.name);
    starts(&found)
}

fn new(time: EventTime, rule: RepeatRule) -> Counting {
    Counting::New {
        time,
        rule: Some(rule),
        waiting: Vec::new(),
    }
}

fn timed(time: EventTime) -> EventWish {
    EventWish {
        time: Some(time),
        ..EventWish::default()
    }
}

fn ruled(rule: Option<RepeatRule>) -> EventWish {
    EventWish {
        repeats: Some(rule),
        ..EventWish::default()
    }
}

fn change(world: &World, wish: EventWish) -> EventWork {
    EventWork::Change {
        seen: world.seen("Stand-up", None),
        wish: Box::new(wish),
        loses: Box::default(),
    }
}

/// Every second week on two days, up to a day.
fn two_days() -> RepeatRule {
    RepeatRule {
        every: 2,
        on: RepeatOn::Weeks {
            days: [Weekday::Tuesday, Weekday::Thursday].into_iter().collect(),
            starts: Weekday::Monday,
        },
        ends: RepeatEnd::On(day(4, 15)),
    }
}

fn whole_day() -> EventTime {
    EventTime::AllDay {
        first: day(3, 15),
        until: day(3, 16),
    }
}

#[tokio::test]
async fn a_change_of_a_series_is_shown_as_the_server_will_have_it() {
    let both = EventWish {
        repeats: Some(Some(two_days())),
        ..timed(hour(3, 16, 14))
    };
    let wishes = [
        (timed(hour(3, 15, 11)), 6),
        (timed(hour(3, 16, 10)), 6),
        (timed(whole_day()), 6),
        (ruled(None), 1),
        (both, 6),
        (titled("Short"), 6),
    ];
    for (wish, count) in wishes {
        for mut world in World::all().await {
            with_series(&mut world).await;
            let before = agenda(&world);
            let work = change(&world, wish.clone());
            let shown = waiting(&world, vec![work.clone()], false);
            assert_eq!(shown.len(), count, "{}: {wish:?}", world.name);
            assert_eq!(shown == before, wish.title.is_some(), "{}", world.name);
            let saved = done(world.act(work, Telling::Nobody).await.unwrap());
            assert!(saved.is_as_wished, "{}", world.name);
            world.agenda_anew().await;
            assert_eq!(shown, agenda(&world), "{}: {wish:?}", world.name);
        }
    }
}

/// A meeting that was moved by itself has a time of its own: it stays there when the series is dragged, before and after the server
/// has it.
#[tokio::test]
async fn a_meeting_with_a_time_of_its_own_stays_when_the_series_moves() {
    for schedules in [false, true] {
        let mut world = World::dav(schedules).await;
        with_series(&mut world).await;
        let one = EventWork::Change {
            seen: world.seen("Stand-up", Some(key(3, 22, 9))),
            wish: Box::new(timed(hour(3, 24, 15))),
            loses: Box::default(),
        };
        done(world.act(one, Telling::Nobody).await.unwrap());
        world.read().await;
        assert!(agenda(&world).contains(&"03-24 15:00".to_owned()));
        let work = change(&world, timed(hour(3, 15, 11)));
        let shown = waiting(&world, vec![work.clone()], false);
        assert!(shown.contains(&"03-15 11:00".to_owned()), "{shown:?}");
        assert!(shown.contains(&"03-24 15:00".to_owned()), "{shown:?}");
        done(world.act(work, Telling::Nobody).await.unwrap());
        world.agenda_anew().await;
        assert_eq!(shown, agenda(&world), "{}", world.name);
    }
}

#[tokio::test]
async fn both_parts_of_a_cut_are_shown_as_the_server_will_have_them() {
    let fortnightly = EventWish {
        repeats: Some(Some(RepeatRule {
            every: 2,
            ends: RepeatEnd::After(2),
            ..weekly()
        })),
        ..titled("Short")
    };
    for wish in [
        EventWish {
            time: Some(hour(4, 6, 10)),
            ..titled("Short")
        },
        fortnightly,
        titled("Short"),
    ] {
        for mut world in World::all().await {
            with_series(&mut world).await;
            let at_five = key(4, 5, 9);
            let work = EventWork::Cut {
                seen: world.seen("Stand-up", Some(at_five)),
                wish: Box::new(wish.clone()),
                key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
            };
            let old = waiting(&world, vec![work.clone()], false);
            assert_eq!(old, ["03-15 09:00", "03-22 09:00", "03-29 09:00"]);
            let mut both = old;
            both.extend(waiting(&world, vec![work], true));
            let cut = world
                .cut("Stand-up", at_five, wish.clone(), Telling::Nobody)
                .await;
            cut.unwrap();
            world.agenda_anew().await;
            assert_eq!(both, agenda(&world), "{}: {wish:?}", world.name);
        }
    }
}

#[tokio::test]
async fn what_waits_is_laid_over_in_the_order_it_was_wished() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        // On Tuesdays at ten; then what is left out is named as the server still names it.
        let moved = change(&world, timed(hour(3, 16, 10)));
        let end = EventWork::End {
            seen: world.seen("Stand-up", Some(key(4, 5, 9))),
        };
        let shown = waiting(&world, vec![moved.clone(), end], false);
        assert_eq!(shown, ["03-16 10:00", "03-23 10:00", "03-30 10:00"]);
        let cut = EventWork::Cut {
            seen: world.seen("Stand-up", Some(key(4, 5, 9))),
            wish: Box::new(timed(hour(4, 8, 12))),
            key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
        };
        let both = vec![moved, cut];
        let shown = waiting(&world, both.clone(), true);
        assert_eq!(shown, ["04-08 12:00", "04-15 12:00", "04-22 12:00"]);
        // And the new one is cut again before any server knows of it, an hour earlier from its second day on.
        let again = |month, of| EventWork::Cut {
            seen: world.seen("Stand-up", Some(key(4, 12, 9))),
            wish: Box::new(timed(hour(month, of, 11))),
            key: NewItemKey::random(at("2027-03-01T08:00:00Z")),
        };
        let all = |last| [both.clone(), vec![last]].concat();
        let shown = waiting(&world, all(again(4, 15)), true);
        assert_eq!(shown, ["04-15 11:00", "04-22 11:00"]);
        let mut works = following(all(again(4, 15)), true);
        works[2].is_followed = false;
        let counting = Counting::Series {
            event: Box::new(world.shelf.event("Stand-up").clone()),
            waiting: works,
        };
        let shown = world.client.counted(&counting, spring()).unwrap();
        assert_eq!(starts(&shown), ["04-08 12:00"]);
    }
}

#[tokio::test]
async fn what_moves_far_comes_into_the_span_and_leaves_it() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let event = Box::new(world.shelf.event("Stand-up").clone());
        let far = |month| Counting::Series {
            event: event.clone(),
            waiting: following(vec![change(&world, timed(hour(month, 15, 9)))], false),
        };
        let june = Span {
            from: at("2027-06-01T00:00:00Z"),
            until: at("2027-07-01T00:00:00Z"),
        };
        let found = world.client.counted(&far(6), june).unwrap();
        assert_eq!(
            starts(&found),
            ["06-15 09:00", "06-22 09:00", "06-29 09:00"]
        );
        let found = world.client.counted(&far(6), spring()).unwrap();
        assert!(found.rows.is_empty(), "{}", world.name);
    }
}

#[tokio::test]
async fn a_new_series_is_shown_as_the_server_will_have_it() {
    let monthly = RepeatRule {
        every: 1,
        on: RepeatOn::MonthDay(31),
        ends: RepeatEnd::After(2),
    };
    for (time, rule) in [
        (hour(3, 15, 9), weekly()),
        (hour(3, 16, 9), two_days()),
        (hour(3, 31, 9), monthly),
        (whole_day(), weekly()),
    ] {
        for mut world in World::all().await {
            let counting = new(time.clone(), rule);
            let shown = starts(&world.client.counted(&counting, spring()).unwrap());
            let says = EventWish {
                repeats: Some(Some(rule)),
                ..titled("Stand-up")
            };
            let made = world.create(time.clone(), says, Telling::Nobody).await;
            done(made.unwrap());
            world.agenda_anew().await;
            assert_eq!(shown, agenda(&world), "{}: {rule:?}", world.name);
        }
    }
}

#[tokio::test]
async fn once_is_counted_on_the_clock_it_is_said_on() {
    for world in World::all().await {
        let once = |time| world.client.counted(&Counting::Once(time), spring());
        assert_eq!(starts(&once(hour(3, 15, 9)).unwrap()), ["03-15 09:00"]);
        assert_eq!(starts(&once(whole_day()).unwrap()), ["03-15 all day"]);
        let EventTime::Timed { start, end } = hour(3, 15, 9) else {
            unreachable!()
        };
        let nowhere = Clock::Zone("Nowhere/Land".to_owned());
        let draft = EventTime::Timed {
            start: (start.0, nowhere.clone()),
            end: (end.0, nowhere),
        };
        // The checks before a call refuse it too.
        let error = once(draft).unwrap_err();
        assert!(matches!(error, Refusal::Invalid(_)), "{error:?}");
        let mut wrong = weekly();
        wrong.every = 0;
        let counting = new(hour(3, 15, 9), wrong);
        let error = world.client.counted(&counting, spring()).unwrap_err();
        assert!(matches!(error, Refusal::Repeats(_)), "{error:?}");
    }
}

#[tokio::test]
async fn what_no_server_has_yet_is_changed_and_cut_like_the_rest() {
    for mut world in World::all().await {
        with_series(&mut world).await;
        let end = EventWork::End {
            seen: world.seen("Stand-up", Some(key(4, 5, 9))),
        };
        let moved = change(&world, timed(hour(3, 16, 10)));
        let again = |rule, works| {
            let counting = Counting::New {
                time: hour(3, 15, 9),
                rule,
                waiting: following(works, false),
            };
            starts(&world.client.counted(&counting, spring()).unwrap())
        };
        let shown = again(Some(weekly()), vec![moved.clone(), end]);
        assert_eq!(shown, ["03-16 10:00", "03-23 10:00", "03-30 10:00"]);
        assert_eq!(again(None, vec![moved]), ["03-16 10:00"]);
        // Once becomes often, before and after a server has it.
        let often = change(&world, ruled(Some(weekly())));
        assert_eq!(again(None, vec![often.clone()]).len(), 6);
        assert_eq!(
            again(Some(weekly()), vec![change(&world, ruled(None))]).len(),
            1
        );
        let once = titled("Once");
        done(
            world
                .create(hour(3, 15, 9), once, Telling::Nobody)
                .await
                .unwrap(),
        );
        world.read().await;
        let counting = Counting::Series {
            event: Box::new(world.shelf.event("Once").clone()),
            waiting: following(vec![often], false),
        };
        let shown = world.client.counted(&counting, spring()).unwrap();
        assert_eq!(starts(&shown).len(), 6, "{}", world.name);
    }
}
