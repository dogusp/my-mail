//! What a search among the events shows. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::calendar::{CalendarRights, Look, Offers, Room, Row, Shape, ShownView};
use my_mail_core::{AccountKind, AccountSummary, Place};

use super::super::calendar_rows::tests::{HOUR, all_day, day, row, shown, timed, wall};
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

struct Run {
    view: CalendarSearchView,
    work: AccountSummary,
}

fn id(number: i64) -> CalendarId {
    CalendarId::from_raw(number).expect("a calendar")
}

fn listed(number: i64, account: &AccountSummary, name: &str) -> ListedCalendar {
    ListedCalendar {
        id: id(number),
        account: account.id,
        name: name.to_owned(),
        look: Look {
            swatch: 0,
            shape: Shape::Square,
        },
        is_hidden: false,
        is_main: number == 1,
        is_opened: false,
        colleague: None,
        is_closed: false,
        waits: false,
        is_going: false,
        rights: CalendarRights::default(),
        offers: Offers::default(),
    }
}

fn found(row: Row, title_marks: &str) -> FoundRow {
    FoundRow {
        row,
        title_marks: title_marks.to_owned(),
        place_marks: String::new(),
    }
}

/// The time of day so many days after 17 December, for days outside of that month.
fn later(days: i64, hour: i64) -> OccurrenceTime {
    let OccurrenceTime::Timed(start, end) = timed(17, hour, 1) else {
        unreachable!("a time was asked for");
    };
    let by = |at: my_mail_core::Timestamp| {
        my_mail_core::Timestamp::from_unix_millis(at.unix_millis() + days * 24 * HOUR)
    };
    OccurrenceTime::Timed(by(start), by(end))
}

fn over(mut row: Row) -> Row {
    row.phase = EventPhase::Past;
    row
}

impl Run {
    /// Two calendars that are on, one that is hidden and one that is being deleted.
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let mut view = CalendarSearchView::default();
        view.apply(&Event::Accounts(vec![work.clone()]));
        let mut run = Self { view, work };
        run.list(false);
        run.view.set_shown(true);
        assert_eq!(
            run.view.take_effects(),
            [] as [crate::bridge::calendar_search_view::Effect; 0]
        );
        run
    }

    /// The calendars again; `Team events` may be hidden.
    fn list(&mut self, is_hidden: bool) {
        let one = |number, name| listed(number, &self.work, name);
        let calendars = vec![
            one(1, "Calendar"),
            ListedCalendar {
                is_hidden: true,
                ..one(2, "Holidays")
            },
            ListedCalendar {
                is_going: true,
                ..one(3, "Old")
            },
            ListedCalendar {
                is_hidden,
                ..one(4, "Team events")
            },
        ];
        let told = Event::Calendar(CalendarEvent::Calendars(calendars));
        assert!(self.view.apply(&told));
    }

    /// What was asked of the core last.
    fn asked(&mut self) -> Option<(u64, EventSearch)> {
        let effects = self.view.take_effects();
        effects.into_iter().rev().find_map(|effect| match effect {
            Effect::Send(CalendarCommand::Search { request, search }) => Some((request, search)),
            _ => None,
        })
    }

    fn answer(&mut self, coming: Vec<FoundRow>, earlier: Vec<FoundRow>, is_cut_off: bool) -> bool {
        self.answer_to(self.view.request, coming, earlier, is_cut_off)
    }

    fn answer_to(
        &mut self,
        request: u64,
        coming: Vec<FoundRow>,
        earlier: Vec<FoundRow>,
        is_cut_off: bool,
    ) -> bool {
        let found = EventsFound {
            request,
            coming,
            earlier,
            is_cut_off,
        };
        self.view
            .apply(&Event::Calendar(CalendarEvent::Found(Box::new(found))))
    }

    fn face(&self) -> Face {
        self.view.face(&calendar(NOW))
    }

    fn rows(&self) -> Vec<Line> {
        self.view.rows(&calendar(NOW), &wall())
    }

    /// "planning" and one event that is still to come.
    fn searched() -> Self {
        let mut run = Self::new();
        run.view.set_text("planning");
        assert!(run.answer(
            vec![found(row(1, "Planning", timed(18, 9, 1)), "0+8")],
            vec![],
            false
        ));
        run.view.take_effects();
        run
    }
}

#[test]
fn nothing_is_searched_for_at_first() {
    let run = Run::new();
    let face = run.face();
    assert!(!face.active && face.status.is_none() && face.dates.is_none());
    assert_eq!(face.filter_texts, ["Calendar", "Date"]);
    assert!(face.filters_set.is_empty() && face.choice_texts.is_empty());
    assert_eq!(
        run.rows(),
        [] as [crate::bridge::calendar_search_view::Line; 0]
    );
}

#[test]
fn what_was_found_stands_by_part_and_day() {
    let mut run = Run::new();
    run.view.set_text(" planning ");
    let (request, search) = run.asked().expect("a search");
    assert_eq!(request, 1);
    assert_eq!(search.text, "planning");
    assert_eq!((search.calendar, search.dates), (None, EventDates::Any));
    // Nothing flickers: the view stays until there is an answer.
    assert!(!run.face().active);

    let mut review = row(3, "Release planning", timed(18, 9, 1));
    review.place = Place {
        room: "Planning room".to_owned(),
        ..Place::default()
    };
    let review = FoundRow {
        place_marks: "0+8".to_owned(),
        ..found(review, "8+8")
    };
    assert!(run.answer(
        vec![
            found(row(1, "Planning", timed(17, 14, 1)), "0+8"),
            found(row(2, "Planning week", all_day(18, 20)), "0+8"),
            found(row(4, "Site planning", all_day(18, 19)), "5+8"),
            review,
            found(row(5, "Planning again", later(20, 9)), "0+8"),
        ],
        vec![found(
            over(row(6, "Planning before", timed(7, 9, 1))),
            "0+8"
        )],
        false,
    ));
    let effects = run.view.take_effects();
    assert_eq!(
        effects,
        [
            Effect::FromTheTop,
            Effect::Announce("6 results for “planning”".to_owned()),
        ]
    );
    let rows = run.rows();
    let seen: Vec<_> = rows
        .iter()
        .map(|line| (line.kind, line.title.as_str(), line.start.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("part", "Coming up", ""),
            ("day", "Today", ""),
            ("event", "Planning", "14:00"),
            ("day", "Tomorrow", ""),
            ("all-day", "Planning week", "All day"),
            ("all-day", "Site planning", ""),
            ("event", "Release planning", "09:00"),
            ("day", "Wednesday 6 January 2027", ""),
            ("event", "Planning again", "09:00"),
            ("part", "Earlier", ""),
            ("day", "Monday 7 December", ""),
            ("event", "Planning before", "09:00"),
        ]
    );
    // Whoever hears the row alone hears the year too, where it is another.
    let next_year = &rows[8].spoken_name;
    assert!(
        next_year.contains("Wednesday 6 January 2027, 09:00"),
        "{next_year}"
    );
    let soon = &rows[6].spoken_name;
    assert!(soon.contains("Friday 18 December, 09:00"), "{soon}");
    assert!(!rows[4].group_end && rows[5].group_end);
    assert_eq!(
        (rows[2].end.as_str(), rows[2].marks.as_str()),
        ("15:00", "0+8")
    );
    assert_eq!(
        (rows[2].shape, rows[2].colour.is_empty()),
        ("square", false)
    );
    let room = &rows[6];
    assert_eq!(room.place, "Planning room");
    assert_eq!(
        (room.marks.as_str(), room.place_marks.as_str()),
        ("8+8", "0+8")
    );
    assert!(room.spoken_name.contains("Release planning"));
    assert!(!room.past && rows[11].past);
    assert!(!rows[0].can_be_chosen() && !rows[1].can_be_chosen() && rows[2].can_be_chosen());

    let face = run.face();
    assert!(face.active);
    assert_eq!(face.state, "rows");
    // What was typed stays as it is.
    assert_eq!(face.text, " planning ");
    assert_eq!(face.title, "Results for “planning”");
    assert_eq!(face.count_text, "6");
    assert_eq!(
        face.foot_text,
        "Searched one year back and ahead, in every calendar that is on."
    );
    assert_eq!(run.view.count(), 6);
}

#[test]
fn an_event_without_a_title_and_one_that_is_online() {
    let mut run = Run::new();
    run.view.set_text("planning");
    let mut hidden = row(1, "", timed(17, 14, 1));
    hidden.is_private = true;
    let mut call = row(2, "", timed(17, 16, 1));
    call.is_online = true;
    assert!(run.answer(vec![found(hidden, ""), found(call, "")], vec![], false));
    let rows = run.rows();
    assert_eq!(
        (rows[2].title.as_str(), rows[2].online),
        ("Private event", false)
    );
    assert_eq!(
        (rows[3].title.as_str(), rows[3].online),
        ("(No title)", true)
    );
    assert_eq!(rows[3].place, "Online");
}

#[test]
fn there_can_be_more_or_nothing() {
    let mut run = Run::new();
    run.view.set_text("p");
    let one = || found(row(1, "Planning", timed(18, 9, 1)), "0+1");
    assert!(run.answer(vec![one()], vec![], true));
    let face = run.face();
    assert_eq!(face.count_text, "1+");
    assert_eq!(
        face.foot_text,
        "There are more. Type another word, or choose fewer days."
    );
    assert_eq!(
        face.status.expect("words for the status bar").0,
        "1 or more results for “p”"
    );

    run.view.set_text("plannign");
    // Still what was found before, under the words that found it.
    assert_eq!(run.face().title, "Results for “p”");
    assert!(run.answer(vec![], vec![], false));
    let face = run.face();
    assert!(face.active);
    assert_eq!(face.state, "empty");
    assert_eq!(face.page_title, "No results for “plannign”");
    assert_eq!(
        face.page_note,
        "Check the spelling, try fewer words, or look further back."
    );
    assert!(face.count_text.is_empty() && face.foot_text.is_empty());
    assert_eq!(
        face.status.expect("words for the status bar").0,
        "No results for “plannign”"
    );
    assert_eq!(
        run.rows(),
        [] as [crate::bridge::calendar_search_view::Line; 0]
    );
}

#[test]
fn only_the_last_question_is_answered() {
    let mut run = Run::new();
    run.view.set_text("pl");
    run.view.set_text("plan");
    let (request, _) = run.asked().expect("a search");
    assert_eq!(request, 2);
    assert!(!run.answer_to(1, vec![], vec![], false));
    assert!(!run.face().active);
    assert!(run.answer_to(2, vec![], vec![], false));
    // The same words again, and a space after them, ask nothing.
    run.view.take_effects();
    run.view.set_text("plan ");
    assert_eq!(run.asked(), None);
    // Nor is anything taken in once it is over.
    run.view.close();
    assert!(!run.answer_to(2, vec![], vec![], false));
    assert!(!run.face().active);
}

#[test]
fn it_is_over_without_a_word() {
    for close in [
        CalendarSearchView::close as fn(&mut CalendarSearchView),
        |view: &mut CalendarSearchView| view.set_text(" "),
    ] {
        let mut run = Run::searched();
        run.view.choose_filter("calendar", 1);
        run.view.set_dates(day(1), day(9));
        run.view.take_effects();
        close(&mut run.view);
        assert_eq!(
            run.view.take_effects(),
            [Effect::Send(CalendarCommand::EndSearch)]
        );
        let face = run.face();
        assert!(!face.active && face.text.is_empty() && face.filters_set.is_empty());
        assert!(face.status.is_none() && face.dates.is_none());
        assert_eq!(
            run.rows(),
            [] as [crate::bridge::calendar_search_view::Line; 0]
        );
        // Once is enough.
        close(&mut run.view);
        assert_eq!(
            run.view.take_effects(),
            [] as [crate::bridge::calendar_search_view::Effect; 0]
        );
    }
}

#[test]
fn an_event_that_was_found_is_looked_at() {
    let mut run = Run::searched();
    let rows = run.rows();
    run.view.select(&rows[0].id);
    run.view.select(&rows[1].id);
    assert!(run.view.take_effects().is_empty(), "headings are none");
    run.view.select(&rows[2].id);
    assert_eq!(run.view.take_effects(), [Effect::Look(Key::Draft(1))]);
    assert!(run.rows()[2].current);
    run.view.select(&rows[2].id);
    assert!(run.view.take_effects().is_empty(), "it is there already");

    // The same search again: it is over now, and still the one that is looked at.
    let past = || found(over(row(1, "Planning", timed(18, 9, 1))), "0+8");
    assert!(run.answer(vec![], vec![past()], false));
    assert_eq!(
        run.view.take_effects(),
        [] as [crate::bridge::calendar_search_view::Effect; 0]
    );
    assert!(run.rows()[2].current);
    // It is found no more.
    assert!(run.answer(vec![], vec![], false));
    assert_eq!(run.view.take_effects(), [Effect::LookAway]);

    // Another search begins with none.
    assert!(run.answer(vec![past()], vec![], false));
    let first = run.rows()[2].id.clone();
    run.view.select(&first);
    run.view.set_text("plan");
    run.view.take_effects();
    assert!(run.answer(vec![past()], vec![], false));
    assert_eq!(
        run.view.take_effects(),
        [
            Effect::LookAway,
            Effect::FromTheTop,
            Effect::Announce("1 result for “plan”".to_owned()),
        ]
    );
    // Nor does one stay when the search is closed.
    let first = run.rows()[2].id.clone();
    run.view.select(&first);
    run.view.take_effects();
    run.view.close();
    assert_eq!(
        run.view.take_effects(),
        [Effect::Send(CalendarCommand::EndSearch), Effect::LookAway]
    );
}

#[test]
fn only_in_one_calendar() {
    let mut run = Run::searched();
    run.view.open_filter("calendar");
    let face = run.face();
    assert_eq!(face.choice_texts, ["Calendar", "Team events"]);
    assert_eq!(face.choice_notes, ["Work", "Work"]);
    run.view.choose_filter("calendar", 1);
    let (_, search) = run.asked().expect("another search");
    assert_eq!(
        (search.text.as_str(), search.calendar),
        ("planning", Some(id(4)))
    );
    let face = run.face();
    assert_eq!(face.filter_texts, ["Team events", "Date"]);
    assert_eq!(face.filters_set, ["calendar"]);
    assert!(run.answer(
        vec![found(row(1, "Planning", timed(18, 9, 1)), "")],
        vec![],
        false
    ));
    assert_eq!(run.face().foot_text, "", "not every calendar was searched");

    // It is hidden meanwhile: no filter any more, and the search is made again.
    run.list(true);
    let (_, search) = run.asked().expect("another search");
    assert_eq!(search.calendar, None);
    assert_eq!(run.face().filters_set, [] as [&str; 0]);

    // What isn't there is not chosen.
    for index in [-1, 1, 7] {
        run.view.choose_filter("calendar", index);
    }
    run.view.choose_filter("people", 0);
    run.view.clear_filter("people");
    assert_eq!(run.asked(), None);
    run.view.open_filter("people");
    assert_eq!(run.face().choice_texts, [] as [String; 0]);
}

#[test]
fn only_on_some_days() {
    let mut run = Run::searched();
    run.view.open_filter("date");
    let face = run.face();
    let choices = ["Today", "Next 7 days", "Next 30 days", "This year"];
    assert_eq!(face.choice_texts, choices);
    assert_eq!(face.choice_notes, [] as [String; 0]);
    let ranges = [
        EventDates::Today,
        EventDates::Ahead(7),
        EventDates::Ahead(30),
        EventDates::ThisYear,
    ];
    for (index, (words, dates)) in (0..).zip(choices.into_iter().zip(ranges)) {
        run.view.choose_filter("date", index);
        assert_eq!(run.asked().expect("another search").1.dates, dates);
        let face = run.face();
        assert_eq!(face.filter_texts, ["Calendar", words]);
        assert_eq!(face.filters_set, ["date"]);
        assert_eq!(face.dates, None);
    }
    run.view.choose_filter("date", 4);
    run.view.choose_filter("date", -1);
    assert_eq!(run.asked(), None);

    run.view.set_dates(day(18), day(3));
    let between = EventDates::Between(day(3), day(18));
    assert_eq!(run.asked().expect("another search").1.dates, between);
    let face = run.face();
    assert_eq!(face.filter_texts[1], "3 Dec to 18 Dec");
    assert_eq!(face.dates, Some((day(3), day(18))));
    run.view.set_dates(day(3), day(3));
    assert_eq!(run.face().filter_texts[1], "3 Dec");
    run.asked();

    run.view.choose_filter("calendar", 0);
    assert_eq!(run.face().filters_set, ["calendar", "date"]);
    run.view.clear_filter("date");
    run.view.clear_filter("calendar");
    let (_, search) = run.asked().expect("another search");
    assert_eq!((search.calendar, search.dates), (None, EventDates::Any));
    assert_eq!(run.face().filters_set, [] as [&str; 0]);
}

#[test]
fn searches_of_before() {
    let mut run = Run::new();
    run.view.tell_recents();
    assert_eq!(
        run.view.take_effects(),
        [Effect::Send(CalendarCommand::Recents(RecentsAct::Tell))]
    );
    let told = vec!["planning".to_owned(), "supplier".to_owned()];
    assert!(
        run.view
            .apply(&Event::Calendar(CalendarEvent::Recents(told)))
    );
    assert_eq!(run.face().recents, ["planning", "supplier"]);
    run.view.use_recent(1);
    assert_eq!(run.asked().expect("a search").1.text, "supplier");
    assert_eq!(run.face().text, "supplier");
    run.view.use_recent(2);
    run.view.use_recent(-1);
    run.view.remove_recent(2);
    run.view.remove_recent(-1);
    assert_eq!(
        run.view.take_effects(),
        [] as [crate::bridge::calendar_search_view::Effect; 0]
    );
    run.view.remove_recent(0);
    assert_eq!(run.face().recents, ["supplier"]);
    let forget = RecentsAct::Forget("planning".to_owned());
    assert_eq!(
        run.view.take_effects(),
        [Effect::Send(CalendarCommand::Recents(forget))]
    );
    run.view.clear_recents();
    assert_eq!(run.face().recents, [] as [String; 0]);
    assert_eq!(
        run.view.take_effects(),
        [Effect::Send(CalendarCommand::Recents(RecentsAct::Clear))]
    );
}

#[test]
fn where_esc_goes() {
    let mut run = Run::searched();
    let hint = |run: &Run| run.face().status.expect("words for the status bar").1;
    assert_eq!(hint(&run), "Esc goes back to the week");
    for (view, words, is_news) in [
        (View::Day, "day", true),
        (View::Week, "week", true),
        (View::Month, "month", true),
        (View::Agenda, "agenda", true),
        (View::Agenda, "agenda", false),
        (View::WorkWeek, "week", true),
    ] {
        let days: Vec<_> = (14..28).map(day).collect();
        let behind: ShownView = shown(view, &days, vec![], Room::Lines(5));
        let told = Event::Calendar(CalendarEvent::Shown(Box::new(behind)));
        assert_eq!(run.view.apply(&told), is_news);
        assert_eq!(hint(&run), format!("Esc goes back to the {words}"));
    }
    // An event covers the results: Esc goes back to them.
    run.view.set_shown(false);
    assert_eq!(hint(&run), "");
}

#[test]
fn the_rest_is_none_of_its_business() {
    let mut run = Run::new();
    assert!(
        !run.view
            .apply(&Event::Calendar(CalendarEvent::Changes(vec![])))
    );
    assert_eq!(
        run.view.take_effects(),
        [] as [crate::bridge::calendar_search_view::Effect; 0]
    );
}
