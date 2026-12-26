//! What a view shows, and what is chosen in it: pure, from rows as the store gives them.

use my_mail_model::{
    AccountId, Answer, CalendarId, CalendarRecord, CalendarRights, Day, EventId, OccurrenceTime,
    PlaceName, Privacy, RemoteCalendar, Rgb, ShowAs, Subject,
};
use my_mail_store::{
    CalendarMonth, CalendarView, EventSigns, MonthDay, ShownCalendar, ViewRow, Waits,
};

use super::super::chosen::{Chosen, Gone, Landing, half_hours};
use super::super::days::tests::{day, wall};
use super::super::shown::{self, Asked, Here, Listed, Standing, Stored};
use super::super::*;
use super::local;
use crate::agenda::{Known, Phase};

pub(in crate::calendar) fn here(now: &str) -> Here {
    Here {
        now: local(now),
        wall: wall("Europe/Berlin"),
        week: WorkWeek::default(),
        work: WorkHours::default(),
        has_week_numbers: true,
        second: None,
    }
}

pub(in crate::calendar) fn calendar(
    number: i64,
    account: AccountId,
    colour: Option<Rgb>,
) -> ShownCalendar {
    ShownCalendar {
        id: CalendarId::from_raw(number).unwrap(),
        account,
        record: CalendarRecord {
            calendar: RemoteCalendar {
                id: format!("calendar-{number}").parse().unwrap(),
                version: None,
                name: format!("Calendar {number}"),
                colour,
                is_main: number == 1,
                is_own: true,
                rights: CalendarRights {
                    see_details: true,
                    see_private: true,
                    add: true,
                    change: true,
                    delete: true,
                    rename: true,
                    remove: true,
                },
            },
            keeps_colour: true,
            usual_reminders: Vec::new(),
            makes_links: None,
        },
        is_hidden: false,
        own_colour: None,
        own_shape: None,
        is_opened: false,
        waits: false,
        is_going: false,
        is_moving: false,
        is_for_new: false,
    }
}

pub(super) fn row(number: i64, time: OccurrenceTime) -> ViewRow {
    ViewRow {
        event: EventId::from_raw(number).unwrap(),
        key: None,
        calendar: CalendarId::from_raw(1).unwrap(),
        title: Subject::new(&format!("Event {number}")),
        place: PlaceName::default(),
        time,
        show_as: ShowAs::Busy,
        privacy: Privacy::Normal,
        answer: None,
        reminder: None,
        signs: EventSigns {
            repeats: false,
            has_people: false,
            is_online: false,
            can_join: false,
            has_files: false,
            is_own: true,
            is_cancelled: false,
            is_tentative: false,
            wants_answer: false,
        },
        waits: Waits::Nothing,
    }
}

pub(super) fn timed(from: &str, until: &str) -> OccurrenceTime {
    OccurrenceTime::Timed(local(from), local(until))
}

fn stored(rows: Vec<ViewRow>) -> Stored {
    Stored::from(CalendarView {
        rows,
        not_here: Vec::new(),
        is_cut_off: false,
        first_day_only: Vec::new(),
        untold: Vec::new(),
        from_agenda: Vec::new(),
    })
}

fn asked(view: View, anchor: Day, days: usize) -> Asked {
    let fits = Fits {
        days,
        columns: 3,
        month: Room::Lines(3),
    };
    Asked {
        request: 7,
        stretch: Stretch::new(view, anchor, fits.days, &WorkWeek::default()),
        fits,
    }
}

fn show(asked: &Asked, stored: &Stored, here: &Here) -> ShownView {
    let account = AccountId::random();
    let (listed, _) = Listed::of(&[calendar(1, account, None)]);
    let standing = Standing {
        known: Known::Current,
        troubles: Vec::new(),
    };
    shown::view(asked, stored, &[], &[account], &listed, standing, here)
}

/// Shown, with this chosen in it.
fn settled(chosen: &Chosen, view: &mut ShownView) -> Chosen {
    let chosen = chosen.settled(view).unwrap();
    view.chosen = Some(chosen.cursor());
    chosen
}

const TUESDAY: (u16, u8, u8) = (2026, 12, 22);

fn tuesday() -> Day {
    day(TUESDAY.0, TUESDAY.1, TUESDAY.2)
}

#[test]
fn a_day_has_what_touches_it_and_nothing_else() {
    let here = here("2026-12-22T10:00");
    let rows = vec![
        row(1, timed("2026-12-21T23:00", "2026-12-22T00:00")),
        row(2, timed("2026-12-21T23:00", "2026-12-22T00:30")),
        row(3, timed("2026-12-22T00:00", "2026-12-22T00:00")),
        row(4, timed("2026-12-22T23:30", "2026-12-23T01:00")),
        row(5, timed("2026-12-23T00:00", "2026-12-23T01:00")),
        row(6, OccurrenceTime::AllDay(tuesday(), tuesday().plus(1))),
        row(7, OccurrenceTime::AllDay(tuesday().plus(-1), tuesday())),
    ];
    let shown = show(&asked(View::Day, tuesday(), 1), &stored(rows), &here);
    let titles: Vec<&str> = shown.rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles, ["Event 6", "Event 2", "Event 3", "Event 4"]);
    assert_eq!((shown.days[0].events, shown.days[0].all_day), (4, 1));
    assert_eq!(shown.title, Title::Day(tuesday()));
    assert_eq!((shown.request, shown.week), (7, Some(52)));
    assert_eq!(shown.now.unwrap().minute, 600);
}

#[test]
fn a_work_week_leaves_out_what_is_on_its_weekend() {
    // Five days with room for ten work days: Friday and the Monday after stand beside each other when three fit.
    let saturday = timed("2026-12-26T10:00", "2026-12-26T11:00");
    let monday = timed("2026-12-28T10:00", "2026-12-28T11:00");
    let asked = asked(View::WorkWeek, day(2026, 12, 25), 3);
    let days = &asked.stretch.days;
    assert!(days.contains(&day(2026, 12, 25)) && !days.contains(&day(2026, 12, 26)));
    let stored = stored(vec![row(1, saturday), row(2, monday)]);
    let shown = show(&asked, &stored, &here("2026-12-22T10:00"));
    assert!(shown.rows.iter().all(|row| row.title != "Event 1"));
    assert_eq!(
        shown.rows.len(),
        usize::from(days.contains(&day(2026, 12, 28)))
    );
}

#[test]
fn the_days_when_the_clocks_change_have_their_own_length() {
    // 23 hours, then 25.
    for (date, from, until) in [
        (day(2027, 3, 28), "2027-03-28T01:00", "2027-03-28T04:00"),
        (day(2027, 10, 31), "2027-10-31T01:00", "2027-10-31T04:00"),
    ] {
        let stored = stored(vec![
            row(1, timed(from, until)),
            row(2, OccurrenceTime::AllDay(date, date.plus(1))),
        ]);
        let shown = show(&asked(View::Day, date, 1), &stored, &here(from));
        let ViewBody::Hours(grid) = &shown.body else {
            panic!("{:?}", shown.body);
        };
        assert_eq!(grid.bars.len(), 1);
        let block = &grid.days[0].blocks[0];
        assert_eq!((block.from, block.until), (60, 240), "{date:?}");
        assert_eq!(shown.days.len(), 1);
    }
}

#[test]
fn an_event_is_ahead_goes_on_and_is_over() {
    let mut online = row(1, timed("2026-12-22T10:00", "2026-12-22T11:00"));
    (online.signs.is_online, online.signs.can_join) = (true, true);
    let mut cancelled = online.clone();
    cancelled.signs.is_cancelled = true;
    let asked = asked(View::Day, tuesday(), 1);
    for (now, phase, joins) in [
        ("2026-12-22T09:44", Phase::Ahead, false),
        ("2026-12-22T09:45", Phase::Ahead, true),
        ("2026-12-22T10:00", Phase::Now, true),
        ("2026-12-22T10:59", Phase::Now, true),
        ("2026-12-22T11:00", Phase::Past, false),
    ] {
        let shown = show(&asked, &stored(vec![online.clone()]), &here(now));
        let row = &shown.rows[0];
        assert_eq!((row.phase, row.joins), (phase, joins), "{now}");
        assert!(row.is_online);
        let shown = show(&asked, &stored(vec![cancelled.clone()]), &here(now));
        assert!(!shown.rows[0].joins, "{now}");
    }
    let mut whole = row(1, OccurrenceTime::AllDay(tuesday(), tuesday().plus(1)));
    (whole.signs.is_online, whole.signs.can_join) = (true, true);
    let shown = show(&asked, &stored(vec![whole]), &here("2026-12-22T00:00"));
    assert_eq!(
        (shown.rows[0].phase, shown.rows[0].joins),
        (Phase::Now, false)
    );
}

#[test]
fn only_what_takes_time_overlaps() {
    let mut free = row(3, timed("2026-12-22T10:00", "2026-12-22T11:00"));
    free.show_as = ShowAs::Free;
    let mut unanswered = row(4, timed("2026-12-22T12:00", "2026-12-22T13:00"));
    unanswered.answer = Some(Answer::None);
    let rows = vec![
        row(1, timed("2026-12-22T10:00", "2026-12-22T11:00")),
        row(2, timed("2026-12-22T10:30", "2026-12-22T11:30")),
        free,
        unanswered,
    ];
    let shown = show(
        &asked(View::Day, tuesday(), 1),
        &stored(rows),
        &here("2026-12-22T09:00"),
    );
    let of = |title: &str| {
        let row = shown.rows.iter().find(|row| row.title == title).unwrap();
        let first = |found: Overlapped| (shown.rows[found.first].title.as_str(), found.more);
        row.overlaps.map(first)
    };
    assert_eq!(of("Event 1"), Some(("Event 2", 0)));
    assert_eq!(of("Event 2"), Some(("Event 1", 0)));
    assert_eq!((of("Event 3"), of("Event 4")), (None, None));
}

#[test]
fn a_month_counts_what_it_does_not_name() {
    let asked = asked(View::Month, tuesday(), 7);
    let place = asked.stretch.days.iter().position(|day| *day == tuesday());
    let place = place.unwrap();
    let mut days = vec![MonthDay::default(); asked.stretch.days.len()];
    days[place] = MonthDay {
        shown: vec![0, 1, 2],
        all: 9,
    };
    let rows = (0..3).map(|n| {
        row(
            n + 1,
            timed(
                &format!("2026-12-22T1{n}:00"),
                &format!("2026-12-22T1{n}:30"),
            ),
        )
    });
    let mut month = CalendarMonth {
        rows: rows.collect(),
        days,
        not_here: Vec::new(),
        is_cut_off: false,
        first_day_only: Vec::new(),
        untold: Vec::new(),
        from_agenda: Vec::new(),
    };
    let here = here("2026-12-22T09:00");
    let shown = show(&asked, &Stored::from(month.clone()), &here);
    assert_eq!(shown.days[place].events, 9);
    assert_eq!(shown.title, Title::Month(day(2026, 12, 1)));
    let ViewBody::Month(grid) = &shown.body else {
        panic!("{:?}", shown.body);
    };
    let cell = &grid.weeks[place / 7].days[place % 7];
    assert_eq!((cell.all, cell.rows.len() + cell.more), (9, 9));
    // The calendar of one of them went between two looks into the store.
    month.rows[1].calendar = CalendarId::from_raw(99).unwrap();
    let shown = show(&asked, &Stored::from(month), &here);
    assert_eq!((shown.rows.len(), shown.days[place].events), (2, 8));
}

/// What was written and not sent.
fn draft(id: i64, account: AccountId, time: OccurrenceTime) -> WrittenEvent {
    WrittenEvent {
        id,
        account,
        calendar: None,
        key: None,
        is_change: false,
        title: format!("Draft {id}"),
        time,
        place: "Room 2".to_owned(),
        is_online: false,
        repeats: true,
        has_people: false,
        is_private: false,
        at: local("2026-12-22T08:00"),
    }
}

#[test]
fn what_was_written_and_not_sent_is_where_it_would_be() {
    let here = here("2026-12-22T09:00");
    let account = AccountId::random();
    let mut stored = stored(vec![row(1, timed("2026-12-22T10:00", "2026-12-22T11:00"))]);
    let hidden = WrittenEvent {
        calendar: CalendarId::from_raw(1),
        ..draft(1, account, timed("2026-12-22T10:30", "2026-12-22T11:00"))
    };
    let day_after = tuesday().plus(1);
    stored.written = vec![
        hidden,
        draft(2, account, timed("2026-12-23T10:30", "2026-12-23T11:00")),
        // It ends before it begins, and is there all the same.
        draft(3, account, timed("2026-12-22T14:00", "2026-12-22T13:00")),
        draft(4, account, OccurrenceTime::AllDay(tuesday(), tuesday())),
        draft(5, account, OccurrenceTime::AllDay(day_after, day_after)),
    ];
    let shown = show(&asked(View::Day, tuesday(), 1), &stored, &here);
    let titles: Vec<&str> = shown.rows.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles, ["Draft 4", "Event 1", "Draft 1", "Draft 3"]);
    let first = &shown.rows[2];
    assert_eq!(
        (&first.key, first.meaning),
        (&Key::Draft(1), Meaning::Draft)
    );
    assert_eq!(first.calendar, CalendarId::from_raw(1));
    assert_eq!(first.place.room, "Room 2");
    assert!(first.repeats && !first.has_people && !first.joins);
    // It takes the user's time, as it will once it is sent.
    assert_eq!(shown.rows[1].overlaps.map(|found| found.first), Some(2));
    assert_eq!(shown.rows[3].calendar, None);
    // A month counts it beside what the store counted.
    let asked = asked(View::Month, tuesday(), 7);
    let mut month = Stored::from(CalendarMonth {
        rows: Vec::new(),
        days: vec![MonthDay::default(); asked.stretch.days.len()],
        not_here: Vec::new(),
        is_cut_off: false,
        first_day_only: Vec::new(),
        untold: Vec::new(),
        from_agenda: Vec::new(),
    });
    month.written.clone_from(&stored.written);
    let shown = show(&asked, &month, &here);
    let place = asked.stretch.days.iter().position(|day| *day == tuesday());
    assert_eq!(shown.days[place.unwrap()].events, 3);
}

#[test]
fn what_is_on_its_way_to_another_calendar_says_so() {
    let mut stored = stored(vec![
        row(1, timed("2026-12-22T10:00", "2026-12-22T11:00")),
        row(2, timed("2026-12-22T12:00", "2026-12-22T13:00")),
        row(3, timed("2026-12-22T14:00", "2026-12-22T15:00")),
    ]);
    let event = |number| EventId::from_raw(number).unwrap();
    stored.moves = vec![(event(1), Saving::Moving), (event(3), Saving::NotMoved)];
    let here = here("2026-12-22T08:00");
    let shown = show(&asked(View::Day, tuesday(), 1), &stored, &here);
    let saving: Vec<_> = shown.rows.iter().map(|row| row.saving).collect();
    assert_eq!(saving, [Saving::Moving, Saving::Saved, Saving::NotMoved]);
}

#[test]
fn a_look_is_given_once_and_stays() {
    let account = AccountId::random();
    let red = Rgb([0xc0, 0x20, 0x20]);
    let mut all = vec![calendar(1, account, Some(red)), calendar(2, account, None)];
    let (first, new) = Listed::of(&all);
    assert_eq!(new.len(), 2);
    assert_eq!(new[0].1.own_colour, None, "the server's stays the server's");
    assert!(new[1].1.own_colour.is_some());
    for (one, (_, look)) in all.iter_mut().zip(&new) {
        one.own_colour = look.own_colour;
        one.own_shape = look.own_shape;
    }
    // Another one comes before them, and nothing changes.
    all.insert(0, calendar(3, account, None));
    let (second, new) = Listed::of(&all);
    assert_eq!(new.len(), 1);
    assert_eq!(second.all[1..], first.all);
    assert_ne!(second.all[0].look, second.all[1].look);
    assert_ne!(second.all[0].look, second.all[2].look);
}

// ----- What is chosen -----

fn chosen_event(view: &ShownView, title: &str, on: Day) -> Chosen {
    let row = view.rows.iter().find(|row| row.title == title).unwrap();
    let pointed = Pointed::Event {
        key: row.key.clone(),
        day: on,
    };
    Chosen::pointed(view, &pointed, 0).unwrap()
}

fn title_of(view: &ShownView, chosen: &Chosen) -> Option<String> {
    let On::Event(row) = chosen.cursor().on else {
        return None;
    };
    Some(view.rows[row].title.clone())
}

#[test]
fn an_event_stays_chosen_while_others_come_and_when_it_moves() {
    let here = here("2026-12-22T09:00");
    let asked = asked(View::Week, tuesday(), 7);
    let later = row(1, timed("2026-12-22T14:00", "2026-12-22T15:00"));
    let view = show(&asked, &stored(vec![later.clone()]), &here);
    let chosen = chosen_event(&view, "Event 1", tuesday());
    assert_eq!(chosen.minute(), 14 * 60);

    let earlier = row(2, timed("2026-12-22T10:00", "2026-12-22T11:00"));
    let mut view = show(&asked, &stored(vec![earlier.clone(), later]), &here);
    let chosen = settled(&chosen, &mut view);
    assert_eq!(title_of(&view, &chosen).as_deref(), Some("Event 1"));

    // To another time of its day, then to another day.
    for (from, until) in [
        ("2026-12-22T16:00", "2026-12-22T17:00"),
        ("2026-12-24T08:00", "2026-12-24T09:00"),
    ] {
        let moved = row(1, timed(from, until));
        let mut view = show(&asked, &stored(vec![earlier.clone(), moved]), &here);
        let chosen = settled(&chosen, &mut view);
        assert_eq!(title_of(&view, &chosen).as_deref(), Some("Event 1"));
        let at = wall("Europe/Berlin").at(local(from));
        assert_eq!((chosen.day(), chosen.minute()), (at.day, at.minute));
    }

    // Gone: the free time where it was.
    let mut view = show(&asked, &stored(vec![earlier]), &here);
    let chosen = settled(&chosen, &mut view);
    let free = On::Free {
        from: 14 * 60,
        until: 14 * 60 + 30,
    };
    assert_eq!((chosen.day(), chosen.cursor().on), (tuesday(), free));
}

#[test]
fn what_is_chosen_goes_from_the_hours_to_the_month_and_back() {
    let here = here("2026-12-22T09:00");
    let event = row(1, timed("2026-12-22T14:00", "2026-12-22T15:00"));
    let week = asked(View::Week, tuesday(), 7);
    let mut hours = show(&week, &stored(vec![event.clone()]), &here);
    let free = Pointed::Free {
        day: tuesday(),
        from: 845,
        until: 845,
    };
    let chosen = Chosen::pointed(&hours, &free, 0).unwrap();

    let month = asked(View::Month, tuesday(), 7);
    let mut days = vec![MonthDay::default(); month.stretch.days.len()];
    let place = month.stretch.days.iter().position(|day| *day == tuesday());
    days[place.unwrap()] = MonthDay {
        shown: vec![0],
        all: 1,
    };
    let mut in_month = show(
        &month,
        &Stored::from(CalendarMonth {
            rows: vec![event],
            days,
            not_here: Vec::new(),
            is_cut_off: false,
            first_day_only: Vec::new(),
            untold: Vec::new(),
            from_agenda: Vec::new(),
        }),
        &here,
    );
    let there = settled(&chosen, &mut in_month);
    assert_eq!((there.day(), there.cursor().on), (tuesday(), On::Day));
    // The time of day is kept for the way back, where the event is now.
    let back = settled(&there, &mut hours);
    assert_eq!(title_of(&hours, &back).as_deref(), Some("Event 1"));
    // An event stays the same in both.
    let there = settled(&back, &mut in_month);
    assert_eq!(title_of(&in_month, &there).as_deref(), Some("Event 1"));
    // The agenda has a choice of its own.
    let agenda = show(
        &asked(View::Agenda, tuesday(), 7),
        &stored(Vec::new()),
        &here,
    );
    assert_eq!(there.settled(&agenda), None);
}

#[test]
fn the_keys_leave_a_view_at_its_ends() {
    let here = here("2026-12-22T09:00");
    let none = stored(Vec::new());
    let press = |view: &ShownView, chosen: &Chosen, press| {
        chosen.pressed(view, press, WorkHours::default(), 600)
    };
    let mut week = show(&asked(View::Week, tuesday(), 7), &none, &here);
    let monday = settled(&Chosen::landing(day(2026, 12, 21), 600), &mut week);
    let sunday = settled(&Chosen::landing(day(2026, 12, 27), 600), &mut week);
    let beside = |direction| Gone::Beyond(Landing::Beside(direction));
    assert_eq!(
        press(&week, &monday, Press::Left),
        beside(Direction::Earlier)
    );
    assert_eq!(
        press(&week, &sunday, Press::Right),
        beside(Direction::Later)
    );
    let Gone::To(next) = press(&week, &monday, Press::Right) else {
        panic!("it is on the screen");
    };
    assert_eq!((next.day(), next.minute()), (tuesday(), 600));

    let mut month = show(&asked(View::Month, tuesday(), 7), &none, &here);
    let (first, last) = (month.days[0].day, month.days[month.days.len() - 1].day);
    let on = |day| Gone::Beyond(Landing::On(day));
    let start = settled(&Chosen::landing(first, 600), &mut month);
    let end = settled(&Chosen::landing(last, 600), &mut month);
    assert_eq!(press(&month, &start, Press::Left), on(first.plus(-1)));
    assert_eq!(press(&month, &start, Press::Up), on(first.plus(-7)));
    assert_eq!(press(&month, &end, Press::Right), on(last.plus(1)));
    assert_eq!(press(&month, &end, Press::Down), on(last.plus(7)));
    let middle = settled(&Chosen::landing(tuesday(), 600), &mut month);
    assert_eq!(
        press(&month, &middle, Press::PageDown),
        on(day(2027, 1, 22))
    );
    assert_eq!(press(&month, &middle, Press::PageUp), on(day(2026, 11, 22)));
}

#[test]
fn the_pointer_chooses_whole_half_hours() {
    for (from, until, expected) in [
        (600, 600, (600, 630)),
        (614, 614, (600, 630)),
        (614, 660, (600, 660)),
        (614, 661, (600, 690)),
        // Upwards, the half hour where it began stays in it.
        (614, 575, (570, 630)),
        (1_439, 1_440, (1_410, 1_440)),
        (1_440, 1_440, (1_410, 1_440)),
        (u16::MAX, u16::MAX, (1_410, 1_440)),
        (0, 0, (0, 30)),
    ] {
        assert_eq!(half_hours(from, until), expected, "{from} to {until}");
    }
}

#[test]
fn what_went_is_not_chosen() {
    let here = here("2026-12-22T09:00");
    let view = show(&asked(View::Day, tuesday(), 1), &stored(Vec::new()), &here);
    let gone = Pointed::Event {
        key: Key::Draft(1),
        day: tuesday(),
    };
    let more = Pointed::More {
        day: tuesday(),
        place: 0,
    };
    let elsewhere = Pointed::Day(tuesday().plus(1));
    for pointed in [gone, more, elsewhere] {
        assert_eq!(Chosen::pointed(&view, &pointed, 0), None, "{pointed:?}");
    }
}
