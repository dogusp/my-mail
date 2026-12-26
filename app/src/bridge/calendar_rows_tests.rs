//! The pieces of a view and their words, from what the core laid out. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::calendar::{
    AgendaDays, DayCounts, ListedDay, Look, MARKS, Meaning, MonthCell, NowLine, Overlapped, Room,
    Saving, Shape, Title, View, Wall, WorkHours, grid, month,
};
use my_mail_core::{AccountId, Day, EventPhase, Known, OccurrenceTime, Place, TimeZone, Timestamp};

use super::super::calendar_text::Names;
use super::super::when::tests::{NOW, calendar};
use super::*;

pub(in crate::bridge) const HOUR: i64 = 3_600_000;

pub(in crate::bridge) fn wall() -> Wall {
    Wall::new(TimeZone::UTC)
}

pub(in crate::bridge) fn day(date: u8) -> Day {
    Day::new(2026, 12, date).expect("a day")
}

/// An hour and a half of December, from `date` at `hour` on.
pub(in crate::bridge) fn timed(date: u8, hour: i64, hours: i64) -> OccurrenceTime {
    let start = wall().start_of(day(date)).unix_millis() + hour * HOUR;
    let at = Timestamp::from_unix_millis;
    OccurrenceTime::Timed(at(start), at(start + hours * HOUR))
}

pub(in crate::bridge) fn all_day(from: u8, until: u8) -> OccurrenceTime {
    OccurrenceTime::AllDay(day(from), day(until))
}

pub(in crate::bridge) fn row(number: i64, title: &str, time: OccurrenceTime) -> Row {
    Row {
        key: Key::Draft(number),
        account: "0198c6de-0000-7000-8000-000000000001"
            .parse::<AccountId>()
            .expect("an id"),
        calendar: None,
        look: Look {
            swatch: 0,
            shape: Shape::Square,
        },
        title: title.to_owned(),
        place: Place::default(),
        is_online: false,
        time,
        meaning: Meaning::Busy,
        phase: EventPhase::Ahead,
        saving: Saving::Saved,
        is_private: false,
        repeats: false,
        has_people: false,
        joins: false,
        is_untold: false,
        is_first_only: false,
        overlaps: None,
    }
}

/// The view of these days with these events, as the core lays them out.
pub(in crate::bridge) fn shown(view: View, days: &[Day], rows: Vec<Row>, room: Room) -> ShownView {
    let times: Vec<OccurrenceTime> = rows.iter().map(|row| row.time).collect();
    let is_on = |time: &OccurrenceTime, day: Day| {
        let (from, until) = (wall().start_of(day), wall().start_of(day.plus(1)));
        match *time {
            OccurrenceTime::AllDay(first, end) => (first..end).contains(&day),
            OccurrenceTime::Timed(start, end) => start < until && end > from,
        }
    };
    let counts: Vec<DayCounts> = days
        .iter()
        .map(|day| {
            let rows: Vec<usize> = (0..times.len())
                .filter(|row| is_on(&times[*row], *day))
                .collect();
            DayCounts {
                all: rows.len(),
                rows,
            }
        })
        .collect();
    let body = match view {
        View::Month => ViewBody::Month(month(&times, &counts, days[0], &wall(), room)),
        View::Agenda => ViewBody::Agenda(AgendaDays::default()),
        _ => ViewBody::Hours(grid(&times, days, &wall(), 2)),
    };
    let now = Timestamp::from_unix_millis(NOW);
    ShownView {
        request: 1,
        view,
        title: Title::Days(days[0], *days.last().expect("a day")),
        week: Some(51),
        earlier: days[0].plus(-7),
        later: days[0].plus(7),
        days: days
            .iter()
            .map(|shown| ShownDay {
                day: *shown,
                is_today: *shown == day(17),
                is_work_day: true,
                is_of_month: shown.date().1 == 12,
                week: 51,
                events: 0,
                all_day: 0,
            })
            .collect(),
        rows,
        body,
        chosen: None,
        work: WorkHours::default(),
        now: NowLine::on(days, now, &wall()),
        week_numbers: true,
        second_clock: None,
        known: Known::Current,
        troubles: Vec::new(),
        not_here: Vec::new(),
        is_cut_off: false,
    }
}

pub(in crate::bridge) fn week() -> Vec<Day> {
    (14..=18).map(day).collect()
}

fn drawn(view: &ShownView, narrow: bool) -> Vec<Piece> {
    let (calendar, wall, names) = (calendar(NOW), wall(), Names::default());
    let words = Words {
        calendar: &calendar,
        wall: &wall,
        names: &names,
    };
    pieces(view, &words, narrow.then_some(MARKS))
}

fn kinds(pieces: &[Piece]) -> Vec<&str> {
    pieces.iter().map(|piece| piece.kind).collect()
}

#[test]
fn an_event_is_a_block_in_its_day() {
    let mut stand_up = row(1, "Stand-up", timed(15, 10, 1));
    stand_up.place.room = "Room 4".to_owned();
    (stand_up.is_online, stand_up.repeats, stand_up.saving) = (true, true, Saving::Waiting);
    let view = shown(View::WorkWeek, &week(), vec![stand_up], Room::Lines(3));
    let drawn = drawn(&view, false);
    let [block] = drawn.as_slice() else {
        panic!("{drawn:?}");
    };
    assert_eq!(
        (block.kind, block.day, block.top, block.bottom),
        ("block", 1, 600, 660)
    );
    assert_eq!(
        (block.time.as_str(), block.range.as_str()),
        ("10:00", "10:00–11:00")
    );
    assert_eq!(
        (block.place.as_str(), block.signs.as_str()),
        ("Room 4 and online", "retry offline")
    );
    assert_eq!(
        block.spoken,
        "Waiting to be saved. Stand-up. Tuesday 15 December, 10:00 to 11:00. Room 4 and online. Repeats."
    );
    assert!(!block.crowded && !block.over);

    // Nobody can work out when it repeats.
    let mut odd = row(1, "Rotation", timed(15, 10, 1));
    (odd.repeats, odd.is_first_only) = (true, true);
    let view = shown(View::WorkWeek, &week(), vec![odd], Room::Lines(3));
    assert_eq!(
        self::drawn(&view, false)[0].spoken,
        "Rotation. Tuesday 15 December, 10:00 to 11:00. Repeats, only the first day is known."
    );
}

#[test]
fn what_has_no_room_beside_the_others_is_a_number() {
    let rows = (0..4)
        .map(|at| row(at, "Meeting", timed(15, 9, 2)))
        .collect();
    let view = shown(View::WorkWeek, &week(), rows, Room::Lines(3));
    let drawn = drawn(&view, false);
    let more = drawn
        .iter()
        .find(|piece| piece.kind == "more")
        .expect("a number");
    let blocks: Vec<&Piece> = drawn.iter().filter(|piece| piece.kind == "block").collect();
    assert_eq!(more.more, format!("+{}", 4 - blocks.len()));
    assert_eq!(
        more.spoken,
        format!("{} more at 09:00. Tuesday 15 December.", 4 - blocks.len())
    );
    assert!(blocks.iter().all(|block| block.crowded));
}

#[test]
fn whole_days_stand_over_the_hours() {
    let rows = (0..5).map(|at| row(at, "Fair", all_day(15, 17))).collect();
    let view = shown(View::WorkWeek, &week(), rows, Room::Lines(3));
    let drawn = drawn(&view, false);
    assert_eq!(
        kinds(&drawn),
        ["bar", "bar", "bar", "more-bars", "more-bars"]
    );
    assert_eq!((drawn[0].day, drawn[0].days, drawn[2].lane), (1, 2, 2));
    assert_eq!((drawn[3].lane, drawn[3].more.as_str()), (3, "2 more"));
    assert_eq!(
        drawn[0].spoken,
        "Fair. Tuesday 15 December to Wednesday 16 December, all day."
    );
    assert_eq!(drawn[0].time, "");
    assert_eq!(lanes(&view.body), 4);
}

#[test]
fn a_month_has_lines_or_marks() {
    let days: Vec<Day> = (0..35)
        .map(|ahead| Day::new(2026, 11, 30).expect("a day").plus(ahead))
        .collect();
    let rows = || {
        vec![
            row(1, "Fair", all_day(5, 9)),
            row(2, "Lunch", timed(8, 12, 1)),
            row(3, "Call", timed(8, 15, 1)),
        ]
    };
    let view = shown(View::Month, &days, rows(), Room::Lines(5));
    let wide = drawn(&view, false);
    // Over a weekend the bar goes on in the next week.
    assert_eq!(kinds(&wide), ["bar", "bar", "line", "line"]);
    assert_eq!(
        (
            wide[0].week,
            wide[0].goes_on,
            wide[1].week,
            wide[1].from_earlier
        ),
        (0, true, 1, true)
    );
    assert_eq!(wide[0].event, wide[1].event);
    assert_eq!(
        (wide[2].day, wide[2].lane + 1, wide[3].lane),
        (1, wide[3].lane, wide[2].lane + 1)
    );
    let view = shown(View::Month, &days, rows(), Room::Marks);
    let narrow = drawn(&view, true);
    assert_eq!(kinds(&narrow), ["mark-bar", "mark-bar", "mark", "mark"]);
    assert_eq!((narrow[2].column, narrow[3].column), (0, 1));
    assert_eq!(narrow[2].lane, narrow[3].lane);
}

#[test]
fn marks_make_room_for_the_number_of_those_without_room() {
    let cell = |rows: usize, more: usize| MonthCell {
        day: day(15),
        under: 0,
        rows: (0..rows).collect(),
        more,
        all: rows + more,
    };
    let shown = |rows, more, marks| {
        let cell = cell(rows, more);
        let (kept, left) = with_room(&cell, Some(marks));
        (kept.len(), left)
    };
    // All of them have room: nothing stands behind them.
    assert_eq!(shown(4, 0, 2), (4, 0));
    assert_eq!(shown(4, 2, 4), (4, 2));
    assert_eq!(shown(4, 2, 2), (2, 4));
    assert_eq!(shown(1, 2, 2), (1, 2));
    // A longer number takes the place of a mark, also when it is only longer for one left out.
    assert_eq!(shown(4, 12, 4), (3, 13));
    assert_eq!(shown(4, 7, 2), (2, 9));
    assert_eq!(shown(4, 8, 2), (1, 11));
    assert_eq!(shown(4, 200, 1), (0, 204));
    // Titles are counted by the core.
    let titles = cell(2, 3);
    assert_eq!(with_room(&titles, None), (&[0, 1][..], 3));
}

#[test]
fn the_choice_marks_every_piece_and_names_the_one_of_its_day() {
    let days: Vec<Day> = (0..35)
        .map(|ahead| Day::new(2026, 11, 30).expect("a day").plus(ahead))
        .collect();
    let view = shown(
        View::Month,
        &days,
        vec![row(1, "Fair", all_day(5, 9))],
        Room::Lines(5),
    );
    let mut pieces = drawn(&view, false);
    let on = |day, on| Some(Cursor { day, minute: 0, on });
    assert_eq!(
        choose(&mut pieces, on(7, On::Event(0)), &view.rows),
        Some(1)
    );
    assert!(pieces.iter().all(|piece| piece.current));
    assert_eq!(choose(&mut pieces, on(7, On::Day), &view.rows), None);
    assert!(pieces.iter().all(|piece| !piece.current));
    assert_eq!(choose(&mut pieces, None, &view.rows), None);
}

#[test]
fn the_edges_of_a_month_have_its_name() {
    let days: Vec<Day> = (0..35)
        .map(|ahead| Day::new(2026, 11, 30).expect("a day").plus(ahead))
        .collect();
    let view = shown(View::Month, &days, Vec::new(), Room::Lines(5));
    let (calendar, wall, names) = (calendar(NOW), wall(), Names::default());
    let words = Words {
        calendar: &calendar,
        wall: &wall,
        names: &names,
    };
    let label = |at: usize, is_month| super::day(&view.days[at], is_month, &words).label;
    assert_eq!(
        [label(0, true), label(1, true), label(2, true)],
        ["30 Nov", "1 Dec", "2"]
    );
    assert_eq!(
        [label(31, true), label(32, true), label(1, false)],
        ["31", "1 Jan", "1"]
    );
    let face = super::day(&view.days[17], true, &words);
    assert_eq!(
        (face.key.as_str(), face.weekday, face.today, face.outside),
        ("2026-12-17", "Thu", true, false)
    );
    assert_eq!(face.spoken, "Thursday 17 December, today, no events.");
    assert_eq!(face.clock, None);
}

#[test]
fn the_list_of_a_day_has_whole_days_first() {
    let list = DayList {
        list: ListedDay {
            day: day(15),
            all_day: vec![1],
            timed: vec![0],
        },
        rows: vec![
            row(1, "Lunch", timed(15, 12, 1)),
            row(2, "", all_day(15, 16)),
        ],
    };
    let (calendar, wall, names) = (calendar(NOW), wall(), Names::default());
    let words = Words {
        calendar: &calendar,
        wall: &wall,
        names: &names,
    };
    let rows = day_list(&list, &words);
    assert_eq!(kinds(&rows), ["bar", "line"]);
    assert_eq!(rows[0].title, "(No title)");
}

#[test]
fn an_event_that_is_said_begins_with_its_state() {
    let mut review = row(1, "Design review", timed(15, 13, 1));
    review.meaning = Meaning::NotAnswered;
    review.overlaps = Some(Overlapped { first: 1, more: 0 });
    let mut night = row(2, "Supplier call", timed(15, 23, 3));
    (night.phase, night.saving, night.is_private) = (EventPhase::Past, Saving::Failed, true);
    let view = shown(View::WorkWeek, &week(), vec![review, night], Room::Lines(3));
    let drawn = drawn(&view, false);
    assert_eq!(
        drawn[0].spoken,
        "Not answered. Design review. Tuesday 15 December, 13:00 to 14:00. Overlaps with Supplier call."
    );
    assert_eq!(
        drawn[1].spoken,
        "Over. Not saved. Private. Supplier call. Tuesday 15 December, 23:00 to Wednesday 16 December, 02:00."
    );
    assert_eq!(drawn[1].signs, "lock error");
    // One on its way to another calendar, and one that didn't get there.
    for (saving, state, signs) in [
        (Saving::Moving, "Still being moved.", "offline"),
        (Saving::NotMoved, "Wasn't moved.", "warning"),
    ] {
        let mut moved = row(3, "Offsite", timed(15, 13, 1));
        moved.saving = saving;
        let view = shown(View::WorkWeek, &week(), vec![moved], Room::Lines(3));
        let drawn = self::drawn(&view, false);
        let words = format!("{state} Offsite. Tuesday 15 December, 13:00 to 14:00.");
        assert_eq!((&drawn[0].spoken, &*drawn[0].signs), (&words, signs));
    }
    // It is saved, but the server's answer was lost.
    let mut offsite = row(3, "Offsite", timed(15, 13, 1));
    offsite.is_untold = true;
    let view = shown(View::WorkWeek, &week(), vec![offsite], Room::Lines(3));
    let untold = self::drawn(&view, false);
    assert_eq!(
        untold[0].spoken,
        "Not sure the others were told. Offsite. Tuesday 15 December, 13:00 to 14:00."
    );
    assert_eq!(untold[0].signs, "warning");
    // Past midnight it is a piece of the next day as well.
    assert_eq!(
        (drawn[1].goes_on, drawn[2].from_earlier, drawn[2].day),
        (true, true, 2)
    );
}
