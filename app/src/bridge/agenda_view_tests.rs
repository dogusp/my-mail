//! The agenda from what the core says: its rows, its pages, the chosen row and what is brought on
//! screen. The day is Thursday 17 December 2026, 10:00.

use my_mail_core::calendar::{Card, CardMeeting, Key};
use my_mail_core::{
    AccountId, AccountKind, AccountTrouble, CalendarAnswer, LinkText, MeetingService, Place,
    Upcoming,
};
use proptest::prelude::*;

use super::super::list_rows::{Step, plan};
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, american, calendar};
use super::*;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

fn at(after: i64) -> Timestamp {
    Timestamp::from_unix_millis(NOW + after)
}

fn today() -> Day {
    calendar(NOW).today().expect("today")
}

/// The account all events of a test are of.
fn work() -> AccountId {
    "0198c6de-0000-7000-8000-000000000001"
        .parse()
        .expect("an account's id")
}

fn id(name: &str) -> EventKey {
    EventKey {
        account: work(),
        event: name
            .replace([' ', '…'], "-")
            .parse()
            .expect("an event's id"),
    }
}

fn row(name: &str, time: CalendarTime) -> AgendaRow {
    AgendaRow {
        id: id(name),
        title: name.to_owned(),
        time,
        from_earlier: false,
        goes_on: false,
        place: Place::default(),
        phase: EventPhase::Ahead,
        join: false,
        overlaps: Vec::new(),
        answer: CalendarAnswer::Accepted,
        private: false,
    }
}

/// A meeting that starts `after` now and lasts half an hour.
fn meeting(name: &str, after: i64) -> AgendaRow {
    let time = CalendarTime::Timed {
        start: at(after),
        end: at(after + 30 * MINUTE),
    };
    row(name, time)
}

fn whole(name: &str) -> AgendaRow {
    let first = today();
    let until = first.plus(1);
    row(name, CalendarTime::AllDay { first, until })
}

fn day(ahead: u8, all_day: &[&str], timed: Vec<AgendaRow>) -> AgendaDay {
    AgendaDay {
        day: today().plus(i32::from(ahead)),
        ahead,
        all_day: all_day.iter().map(|name| whole(name)).collect(),
        timed,
    }
}

fn agenda(days: Vec<AgendaDay>, begun: usize) -> Agenda {
    Agenda {
        known: Known::Current,
        troubles: Vec::new(),
        meetings_today: days.first().map_or(0, |day| day.timed.len()),
        days,
        begun,
        upcoming: None,
    }
}

/// The object, without Qt.
struct Run {
    view: AgendaView,
    calendar: Calendar,
    rows: Vec<Row>,
    did: Vec<Effect>,
}

impl Run {
    /// On screen, with the time.
    fn new(first: Agenda) -> Self {
        let mut run = Self::hidden();
        run.told(first);
        run.show();
        run.now();
        run
    }

    fn hidden() -> Self {
        Self {
            view: AgendaView::default(),
            calendar: calendar(NOW),
            rows: Vec::new(),
            did: Vec::new(),
        }
    }

    fn with(&mut self, call: impl FnOnce(&mut AgendaView, &Calendar)) {
        call(&mut self.view, &self.calendar);
        let new = self.view.rows(&self.calendar);
        let changes = plan(&self.rows, &new, |row| row.key.clone());
        replay(&mut self.rows, changes);
        assert_eq!(self.rows, new);
        self.did.extend(self.view.take_effects());
    }

    fn event(&mut self, event: AgendaEvent) {
        self.with(|view, calendar| {
            view.apply(&Event::Agenda(event), calendar);
        });
    }

    fn calendar_says(&mut self, event: CalendarEvent) {
        self.with(|view, calendar| {
            view.apply(&Event::Calendar(event), calendar);
        });
    }

    fn told(&mut self, agenda: Agenda) {
        self.event(AgendaEvent::Agenda(agenda));
    }

    fn show(&mut self) {
        self.with(|view, calendar| {
            view.set_open(true);
            view.set_shown(true, calendar);
        });
    }

    fn now(&mut self) {
        self.event(AgendaEvent::Now(at(0)));
    }

    fn select(&mut self, title: &str) {
        let key = self.row(title).key.clone();
        self.with(|view, _| view.select(&key));
    }

    fn row(&self, title: &str) -> &Row {
        self.rows
            .iter()
            .find(|row| row.title == title)
            .unwrap_or_else(|| panic!("a row {title}"))
    }

    /// Each row as `kind start title`.
    fn list(&self) -> Vec<String> {
        self.rows
            .iter()
            .map(|row| {
                let words = [row.kind, &row.start, &row.title];
                words
                    .into_iter()
                    .filter(|word| !word.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    fn current(&self) -> Option<&str> {
        let mut current = self.rows.iter().filter(|row| row.current);
        let first = current.next();
        assert!(current.next().is_none(), "one row at most is chosen");
        first.map(|row| row.title.as_str())
    }

    fn did(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.did)
    }

    fn face(&self) -> Face {
        self.view.face(&self.calendar)
    }
}

fn replay(rows: &mut Vec<Row>, steps: Vec<Step<Row>>) {
    for step in steps {
        match step {
            Step::Remove { first, count } => {
                assert!(count > 0 && first + count <= rows.len());
                rows.drain(first..first + count);
            }
            Step::Insert { first, rows: new } => {
                assert!(!new.is_empty() && first <= rows.len());
                rows.splice(first..first, new);
            }
            Step::Change { at, row } => {
                assert_ne!(rows[at], row, "only what is another one is told");
                rows[at] = row;
            }
        }
    }
}

fn week() -> Agenda {
    let mut past = meeting("Design review", -HOUR);
    past.phase = EventPhase::Past;
    past.place.room = "Room 4".to_owned();
    let mut soon = meeting("Stand-up", 10 * MINUTE);
    soon.place.online = Some(MeetingService::Teams);
    soon.join = true;
    let mut call = meeting("Supplier call", 2 * HOUR);
    call.place.online = Some(MeetingService::Zoom);
    call.answer = CalendarAnswer::None;
    call.overlaps = vec!["Workshop".to_owned()];
    agenda(
        vec![
            day(0, &["Release week"], vec![past, soon, call]),
            day(
                1,
                &[
                    "Release week",
                    "Mara on holiday",
                    "Fair",
                    "Office party",
                    "Audit",
                ],
                vec![meeting("Budget check", DAY)],
            ),
            day(7, &[], vec![meeting("Year-end numbers", 7 * DAY)]),
        ],
        1,
    )
}

#[test]
fn the_days_from_top_to_bottom() {
    let run = Run::new(week());
    assert_eq!(
        run.list(),
        [
            "day Today",
            "all-day All day Release week",
            "event 09:00 Design review",
            "now 10:00",
            "event 10:10 Stand-up",
            "event 12:00 Supplier call",
            "day Tomorrow",
            "all-day All day Release week",
            "all-day Mara on holiday",
            "all-day Fair",
            "more 2 more",
            "event 10:00 Budget check",
            "day Thursday 24 December",
            "event 10:00 Year-end numbers",
        ]
    );
    assert_eq!(run.face().state, "rows");
    assert_eq!(run.face().date_text, "Thursday 17 December");
    let ends: Vec<usize> = (0..run.rows.len())
        .filter(|at| run.rows[*at].group_end)
        .collect();
    assert_eq!(ends, [1, 10]);
    assert!(run.row("Design review").past && !run.row("Stand-up").past);
    assert!(run.row("Stand-up").joinable && !run.row("Supplier call").joinable);
    assert!(run.row("Stand-up").online && !run.row("Design review").online);
    assert_eq!(run.row("Supplier call").place, "Online · not answered yet");
    assert_eq!(run.row("Supplier call").overlap, "Overlaps with Workshop");
    assert_eq!(run.row("Supplier call").end, "12:30");
}

#[test]
fn what_a_screen_reader_says() {
    let run = Run::new(week());
    for (title, words) in [
        ("Today", "Today"),
        (
            "Design review",
            "Design review, 09:00 to 09:30, Room 4, over",
        ),
        ("Stand-up", "Stand-up, 10:10 to 10:40, online"),
        (
            "Supplier call",
            "Supplier call, 12:00 to 12:30, online, not answered yet, Overlaps with Workshop",
        ),
        ("Mara on holiday", "Mara on holiday, all day"),
        ("2 more", "2 more, all day"),
    ] {
        assert_eq!(run.row(title).spoken_name, words);
    }
    let now = run.rows.iter().find(|row| row.kind == "now").expect("now");
    assert_eq!(now.spoken_name, "Now, 10:00");
}

#[test]
fn a_meeting_over_several_days_says_until() {
    let mut long = meeting("Offsite", -DAY);
    long.time = CalendarTime::Timed {
        start: at(-DAY),
        end: at(2 * HOUR),
    };
    long.from_earlier = true;
    long.phase = EventPhase::Now;
    let run = Run::new(agenda(vec![day(0, &[], vec![long])], 1));
    let row = run.row("Offsite");
    assert_eq!((row.start.as_str(), row.end.as_str()), ("until", "12:00"));
    assert_eq!(row.spoken_name, "Offsite, until 12:00");
    assert_eq!(run.list().last().map(String::as_str), Some("now 10:00"));
}

#[test]
fn a_day_without_a_meeting() {
    let nothing = |upcoming: Option<(i64, u8)>| {
        let mut agenda = agenda(vec![day(0, &[], Vec::new())], 0);
        agenda.upcoming = upcoming.map(|(after, ahead)| Upcoming {
            id: id("next"),
            start: at(after),
            ahead,
        });
        Run::new(agenda)
    };
    let run = nothing(Some((DAY, 1)));
    assert_eq!(run.list(), ["day Today", "nothing Nothing today"]);
    assert_eq!(run.rows[1].place, "The next meeting is tomorrow at 10:00.");
    assert_eq!(
        run.rows[1].spoken_name,
        "Nothing today. The next meeting is tomorrow at 10:00."
    );
    let run = nothing(None);
    assert_eq!(
        (run.rows[1].place.as_str(), run.rows[1].spoken_name.as_str()),
        ("", "Nothing today")
    );
    // Something that lasts all day is not nothing, and has no time to draw a line at.
    let run = Run::new(agenda(vec![day(0, &["Fair"], Vec::new())], 0));
    assert_eq!(run.list(), ["day Today", "all-day All day Fair"]);
}

#[test]
fn the_line_at_the_present_time_comes_with_the_time() {
    let mut run = Run::hidden();
    run.told(week());
    assert!(!run.list().iter().any(|row| row.starts_with("now")));
    // One that is not wanted.
    run.now();
    assert!(!run.list().iter().any(|row| row.starts_with("now")));
    run.show();
    assert_eq!(
        run.did(),
        [Effect::Send(AgendaCommand::Show { shown: true })],
        "it is revealed when it is there"
    );
    run.now();
    assert_eq!(run.did(), [Effect::Reveal(3)]);
    // A minute later the same row has another time, and nothing jumps.
    run.event(AgendaEvent::Now(at(MINUTE)));
    assert_eq!(run.rows[3].start, "10:01");
    assert_eq!(run.did(), []);
    // Another meeting began: the line goes below it.
    let mut later = week();
    later.begun = 2;
    run.told(later);
    assert_eq!(run.rows[4].kind, "now");
    // Left and opened again: the old time is not shown.
    let leave = |run: &mut Run| {
        run.with(|view, calendar| {
            view.set_shown(false, calendar);
            view.set_open(false);
        });
    };
    leave(&mut run);
    assert!(run.rows.iter().all(|row| row.kind != "now"));
    assert_eq!(
        run.did(),
        [Effect::Send(AgendaCommand::Show { shown: false })]
    );
    leave(&mut run);
    assert_eq!(run.did(), [], "said once");
    run.show();
    run.now();
    assert_eq!(run.did().last(), Some(&Effect::Reveal(4)));
}

#[test]
fn without_a_line_the_agenda_opens_at_its_top() {
    let mut run = Run::new(agenda(vec![day(0, &["Fair"], Vec::new())], 0));
    assert_eq!(run.did().last(), Some(&Effect::Reveal(0)));
}

#[test]
fn choosing_shows_the_details() {
    let mut run = Run::new(week());
    run.did();
    run.select("Stand-up");
    assert_eq!(run.current(), Some("Stand-up"));
    assert_eq!(run.did(), [Effect::Choose(Some(id("Stand-up")))]);
    run.select("Stand-up");
    assert_eq!(run.did(), [], "it is chosen");
    // What cannot be chosen.
    run.select("Today");
    assert_eq!(run.current(), Some("Stand-up"));
    // The same event on two days is chosen on one.
    run.select("Release week");
    assert_eq!(run.current(), Some("Release week"));
    // "2 more" is no event.
    run.select("2 more");
    assert_eq!(
        run.did(),
        [
            Effect::Choose(Some(id("Release week"))),
            Effect::Choose(None)
        ]
    );
}

#[test]
fn the_rest_of_a_day_unfolds() {
    let mut run = Run::new(week());
    run.did();
    let more = run.row("2 more").key.clone();
    // With the mouse: nothing is chosen.
    let mut mouse = Run::new(week());
    mouse.did();
    mouse.with(|view, _| view.show_more(&more));
    assert_eq!(mouse.current(), None);
    assert_eq!(mouse.did(), []);
    // With the keys on it: they go to the first of the rest.
    run.select("2 more");
    run.with(|view, _| view.show_more(&more));
    assert_eq!(run.current(), Some("Office party"));
    assert_eq!(
        run.did().last(),
        Some(&Effect::Choose(Some(id("Office party"))))
    );
    assert!(run.row("Audit").group_end && !run.row("Fair").group_end);
    // It stays so when the calendar is read again.
    run.told(week());
    assert_eq!(run.current(), Some("Office party"));
    // Anything else unfolds nothing.
    let before = run.rows.clone();
    let today = run.rows[0].key.clone();
    run.with(|view, _| view.show_more(&today));
    assert_eq!(run.rows, before);
    // A day that is over is forgotten.
    run.told(agenda(vec![day(0, &[], Vec::new())], 0));
    assert!(run.view.unfolded.is_empty());
}

#[test]
fn the_choice_stays_with_its_event() {
    let mut run = Run::new(week());
    run.select("Supplier call");
    run.did();
    // It was moved to tomorrow.
    let mut moved = week();
    let call = moved.days[0].timed.pop().expect("the call");
    moved.days[1].timed.push(call);
    run.told(moved);
    assert_eq!(run.current(), Some("Supplier call"));
    // It is gone: nothing is chosen, and the details say so themselves.
    let mut gone = week();
    gone.days[0].timed.pop();
    run.told(gone);
    assert_eq!(run.current(), None);
    assert_eq!(run.did(), []);
}

#[test]
fn the_card_opens_the_agenda_at_its_meeting() {
    let mut run = Run::hidden();
    run.told(week());
    run.with(|view, calendar| view.open_at(&id("Budget check"), calendar));
    assert_eq!(run.current(), Some("Budget check"));
    assert_eq!(run.did(), [Effect::Choose(Some(id("Budget check")))]);
    run.show();
    let row = run.rows.iter().position(|row| row.current).expect("chosen");
    assert_eq!(run.did().last(), Some(&Effect::Reveal(row)));
    run.now();
    assert_eq!(run.did(), [], "not on to the present time");
    // One behind "2 more".
    run.with(|view, calendar| view.open_at(&id("Audit"), calendar));
    assert_eq!(run.current(), Some("Audit"));
    // The same again: it is brought back on screen.
    run.did();
    run.with(|view, calendar| view.open_at(&id("Audit"), calendar));
    assert!(matches!(run.did()[..], [Effect::Reveal(_)]));
    // One that was cancelled a moment ago: its details say so, the list shows the present time.
    run.with(|view, calendar| view.open_at(&id("cancelled"), calendar));
    assert_eq!(run.current(), None);
    assert_eq!(
        run.did(),
        [Effect::Choose(Some(id("cancelled"))), Effect::Reveal(3)]
    );
    // "Today".
    run.with(AgendaView::open_today);
    assert_eq!(run.did(), [Effect::Reveal(3)]);
}

#[test]
fn join_is_only_where_the_core_has_it() {
    let mut run = Run::new(week());
    run.did();
    for title in ["Stand-up", "Supplier call", "Today", "Release week"] {
        let row = run.row(title).clone();
        run.with(|view, _| view.join(&row, ParentWindow::none()));
    }
    let join = AgendaCommand::Join {
        event: id("Stand-up"),
        window: ParentWindow::none(),
    };
    assert_eq!(run.did(), [Effect::Send(join)]);
}

#[test]
fn a_link_that_did_not_open_can_be_copied() {
    let mut run = Run::new(week());
    run.did();
    run.event(AgendaEvent::LinkFailed {
        event: id("Stand-up"),
        link: LinkText("https://teams.example.com/join".to_owned()),
    });
    let notice = Notice {
        text: "Couldn't open your browser.".to_owned(),
        offer: Some((
            "Copy the link",
            Offer::Copy("https://teams.example.com/join".to_owned()),
        )),
        error: true,
        undoable: false,
    };
    assert_eq!(run.did(), [Effect::Tell(notice)]);
}

#[test]
fn a_meeting_without_a_link_says_where_to_look() {
    let mut run = Run::new(week());
    run.did();
    run.calendar_says(CalendarEvent::LinkFailed {
        key: Key::Draft(1),
        link: None,
    });
    let notice = Notice {
        text: "This meeting has no link that my-mail knows. Open the event to see its text."
            .to_owned(),
        offer: None,
        error: true,
        undoable: false,
    };
    assert_eq!(run.did(), [Effect::Tell(notice)]);
}

fn page(known: Known, troubles: &[(AccountId, Trouble)]) -> Agenda {
    Agenda {
        known,
        troubles: troubles
            .iter()
            .map(|&(account, trouble)| AccountTrouble { account, trouble })
            .collect(),
        ..agenda(Vec::new(), 0)
    }
}

#[test]
fn a_page_says_why_there_are_no_days() {
    let mut run = Run::hidden();
    let first = run.face();
    assert_eq!(
        (first.state, first.page_note.as_str()),
        ("loading", "Loading your agenda…")
    );
    assert_eq!(first.date_text, "Thursday 17 December");
    let summary = account(AccountKind::WorkOrSchool, "alex@example.com");
    run.with(|view, calendar| {
        view.apply(&Event::Accounts(vec![summary.clone()]), calendar);
    });
    let mut shown = |known, troubles: &[(AccountId, Trouble)]| {
        run.told(page(known, troubles));
        let face = run.face();
        assert_eq!(run.rows.len(), 0);
        (
            face.state,
            face.page_title,
            face.page_note,
            face.page_action,
        )
    };
    let words = |state: &'static str, title: &str, note: &str, action: &'static str| {
        (state, title.to_owned(), note.to_owned(), action)
    };
    assert_eq!(
        shown(Known::Loading, &[]),
        words("loading", "", "Loading your agenda…", "")
    );
    assert_eq!(
        shown(Known::Unavailable { offline: true }, &[]),
        words(
            "offline",
            "Your agenda isn't on this computer yet",
            "It loads when you're back online.",
            "Try again"
        )
    );
    let failed = Known::Unavailable { offline: false };
    let title = "Couldn't load your agenda";
    for (whose, troubles) in [
        ("The server", &[][..]),
        ("Microsoft", &[(summary.id, Trouble::NoAnswer)]),
        // Nobody knows whose the other one is.
        (
            "The server",
            &[
                (summary.id, Trouble::SignInAgain),
                (work(), Trouble::NoAnswer),
            ],
        ),
    ] {
        let keeps = format!("{whose} didn't answer. my-mail keeps trying.");
        assert_eq!(
            shown(failed, troubles),
            words("failed", title, &keeps, "Try again")
        );
    }
    let again = [
        (work(), Trouble::NoCalendar),
        (summary.id, Trouble::SignInAgain),
    ];
    assert_eq!(
        shown(failed, &again),
        words("failed", title, "Work needs you to sign in again.", "")
    );
    assert_eq!(
        shown(failed, &[(summary.id, Trouble::KeyringLocked)]),
        words("failed", title, "Your keyring is locked.", "Try again")
    );
    assert_eq!(
        shown(Known::NoCalendar, &[]),
        words(
            "none",
            "No calendar",
            "None of your accounts has one that my-mail can read.",
            ""
        )
    );
}

#[test]
fn a_page_is_said_once_and_only_while_it_is_seen() {
    let mut run = Run::hidden();
    let none = || page(Known::NoCalendar, &[]);
    run.told(none());
    assert_eq!(run.did(), []);
    run.show();
    run.told(none());
    let said: Vec<Effect> = run
        .did()
        .into_iter()
        .filter(|effect| matches!(effect, Effect::Announce(_)))
        .collect();
    let words = "No calendar. None of your accounts has one that my-mail can read.";
    assert_eq!(said, [Effect::Announce(words.to_owned())]);
    // The days come at last: they open at the present time.
    run.told(week());
    run.now();
    assert_eq!(run.did(), [Effect::Reveal(3)]);
    run.with(|view, _| view.try_again());
    assert_eq!(run.did(), [Effect::Send(AgendaCommand::Refresh)]);
}

/// The week stands in the place of mail as the agenda does: the status bar speaks of today, and no mail is seen.
#[test]
fn another_view_of_the_calendar_keeps_it_open() {
    let mut run = Run::hidden();
    run.told(week());
    run.with(|view, _| view.set_open(true));
    assert_eq!(
        run.did(),
        [Effect::Send(AgendaCommand::Show { shown: true })]
    );
    run.now();
    assert_eq!(run.did(), [], "nobody sees the list");
    assert_eq!(
        run.view.status_text(&run.calendar).as_deref(),
        Some("Today · 3 meetings")
    );
    // Then the agenda, which has the time already, and the week again.
    run.with(|view, calendar| view.set_shown(true, calendar));
    assert_eq!(run.did(), [Effect::Reveal(3)]);
    run.with(|view, calendar| view.set_shown(false, calendar));
    assert_eq!(run.did(), []);
    assert!(run.view.status_text(&run.calendar).is_some());
}

#[test]
fn the_status_bar_says_what_today_holds() {
    let mut run = Run::hidden();
    let text = |run: &Run| run.view.status_text(&run.calendar);
    run.told(week());
    assert_eq!(text(&run), None, "the folder's counts");
    run.show();
    assert_eq!(text(&run).as_deref(), Some("Today · 3 meetings"));
    let mut next = week();
    next.upcoming = Some(Upcoming {
        id: id("Supplier call"),
        start: at(2 * HOUR),
        ahead: 0,
    });
    run.told(next.clone());
    assert_eq!(
        text(&run).as_deref(),
        Some("Today · 3 meetings, next at 12:00")
    );
    let card = |countdown| {
        CalendarEvent::Card(Card {
            content: CardContent::Meeting(CardMeeting {
                id: Key::Draft(1),
                title: "Stand-up".to_owned(),
                start: at(10 * MINUTE),
                end: at(40 * MINUTE),
                countdown,
                place: Place::default(),
                is_online: false,
                joins: false,
                overlaps: None,
            }),
            as_of: None,
        })
    };
    run.calendar_says(card(Countdown::StartsIn(10)));
    assert_eq!(
        text(&run).as_deref(),
        Some("Today · 3 meetings, next in 10 min")
    );
    // It goes on: the one after it is next.
    run.calendar_says(card(Countdown::EndsIn(30)));
    assert_eq!(
        text(&run).as_deref(),
        Some("Today · 3 meetings, next at 12:00")
    );
    run.calendar_says(CalendarEvent::Card(Card {
        content: CardContent::Hidden,
        as_of: None,
    }));
    next.upcoming = Some(Upcoming {
        id: id("Budget check"),
        start: at(DAY),
        ahead: 1,
    });
    next.meetings_today = 1;
    run.told(next.clone());
    assert_eq!(text(&run).as_deref(), Some("Today · 1 meeting"));
    next.meetings_today = 0;
    run.told(next);
    assert_eq!(text(&run).as_deref(), Some("Today · no meetings"));
    run.told(page(Known::Loading, &[]));
    assert_eq!(text(&run).as_deref(), Some(""), "not the folder's");
}

#[test]
fn events_of_others_change_nothing() {
    let mut view = AgendaView::default();
    let calendar = calendar(NOW);
    let gone = AgendaEvent::DetailsGone { event: id("x") };
    assert!(!view.apply(&Event::Agenda(gone), &calendar));
    assert_eq!(view.take_effects(), []);
}

#[test]
fn the_keys_skip_what_cannot_be_chosen() {
    let run = Run::new(week());
    let walk = |mut at: i32, step: i32| {
        let mut titles = Vec::new();
        while let Some(row) = next(&run.rows, at, step) {
            titles.push(run.rows[row].title.clone());
            at = i32::try_from(row).expect("a row");
        }
        titles
    };
    let down = walk(-1, 1);
    assert_eq!(
        down[..4],
        ["Release week", "Design review", "Stand-up", "Supplier call"]
    );
    assert!(down.contains(&"2 more".to_owned()));
    let mut up = walk(i32::try_from(run.rows.len()).expect("few"), -1);
    up.reverse();
    assert_eq!(down, up);
    for (row, step) in [(0, 0), (i32::MAX, 1), (i32::MIN, -1), (100, 1)] {
        assert_eq!(next(&run.rows, row, step), None);
    }
    assert_eq!(next(&[], -1, 1), None);
}

#[test]
fn the_clock_s_conventions() {
    let mut run = Run::new(week());
    run.calendar = american(NOW);
    run.with(|_, _| {});
    assert_eq!(run.row("Stand-up").start, "10:10 AM");
    assert_eq!(run.face().widest_time, "10:00 AM");
    assert_eq!(run.face().date_text, "Thursday, December 17");
}

fn some_days() -> impl Strategy<Value = Agenda> {
    let names = || proptest::collection::hash_set(0_u8..12, 0..6);
    let days = proptest::collection::vec((names(), names()), 1..4);
    (days, 0_usize..7).prop_map(|(days, begun)| {
        let days = (0_u8..)
            .zip(days)
            .map(|(ahead, (all_day, timed))| {
                let whole: Vec<String> = all_day.iter().map(|n| format!("whole {n}")).collect();
                let whole: Vec<&str> = whole.iter().map(String::as_str).collect();
                let timed = timed
                    .iter()
                    .map(|n| meeting(&format!("meeting {n}"), i64::from(*n) * HOUR));
                day(ahead, &whole, timed.collect())
            })
            .collect();
        agenda(days, begun)
    })
}

proptest! {
    /// Whatever the core says after whatever, the model gets there in ranges that are in it.
    #[test]
    fn every_change_can_be_replayed(agendas in proptest::collection::vec(some_days(), 1..6), pick in 0_usize..20) {
        let mut run = Run::hidden();
        run.show();
        run.now();
        for agenda in agendas {
            run.told(agenda);
            let key = run.rows[pick % run.rows.len()].key.clone();
            run.with(|view, _| view.select(&key));
            run.with(|view, _| view.show_more(&key));
            prop_assert!(run.rows.iter().filter(|row| row.current).count() <= 1);
            prop_assert!(run.rows.iter().filter(|row| row.kind == "now").count() <= 1);
        }
    }

    /// What stays is not taken out and put back.
    #[test]
    fn the_same_again_changes_nothing(agenda in some_days()) {
        let mut run = Run::new(agenda.clone());
        run.told(agenda);
        prop_assert_eq!(plan(&run.rows, &run.view.rows(&run.calendar), |row| row.key.clone()), Vec::new());
    }
}
