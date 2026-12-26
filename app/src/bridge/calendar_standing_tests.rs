//! How it stands with the calendars in the status bar. Everything goes in as the object takes it, through `News::of`.

use my_mail_core::calendar::{
    CalendarRights, CalendarsStatus, Deed, ItemChangeId, ListedCalendar, Look, Offers, Room, Shape,
    ShownView, ToldGuests, WaitingChange, WhyNot,
};
use my_mail_core::{AccountSummary, Activity, Event};

use super::super::calendar_rows::tests::{row, shown, timed, week};
use super::super::mail_data::tests::{activity, sync};
use super::super::mail_status_view::StatusView;
use super::super::mail_status_view::tests::{face, two};
use super::super::when::tests::NOW;
use super::*;

struct Run {
    view: StatusView,
    work: AccountSummary,
    home: AccountSummary,
}

impl Run {
    /// The mail is up to date, and the calendar is on the screen.
    fn new() -> Self {
        let (mut view, work, home) = two();
        for account in [&work, &home] {
            view.apply(&sync(account, activity(Activity::UpToDate)));
        }
        view.set_agenda_text(Some("Today · 5 meetings".to_owned()));
        view.set_calendar_shown(true);
        Self { view, work, home }
    }

    fn hear(&mut self, event: CalendarEvent) -> bool {
        self.view.apply(&Event::Calendar(event))
    }

    fn status(&mut self, accounts: Vec<AccountStatus>) {
        let in_part = Vec::new();
        assert!(self.hear(CalendarEvent::Status(CalendarsStatus { accounts, in_part })));
    }

    /// The state, the words and what waits.
    fn said(&mut self) -> (&'static str, String, String) {
        let face = face(&mut self.view);
        (face.state, face.text, face.waiting_text)
    }

    fn list(&mut self, calendars: Vec<ListedCalendar>) {
        assert!(self.hear(CalendarEvent::Calendars(calendars)));
    }

    fn show(&mut self, view: ShownView) {
        assert!(self.hear(CalendarEvent::Shown(Box::new(view))));
    }
}

fn fine(account: &AccountSummary) -> AccountStatus {
    AccountStatus {
        account: account.id,
        trouble: None,
        is_reading: false,
        is_first_load: false,
        synced_at: Some(Timestamp::from_unix_millis(NOW)),
        waiting: 0,
    }
}

fn id(number: i64) -> CalendarId {
    CalendarId::from_raw(number).expect("a calendar")
}

fn listed(number: i64, account: &AccountSummary) -> ListedCalendar {
    ListedCalendar {
        id: id(number),
        account: account.id,
        name: format!("Calendar {number}"),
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

fn change(number: i64, account: &AccountSummary, stands: Stands) -> WaitingChange {
    WaitingChange {
        id: ItemChangeId::from_raw(number).expect("a change"),
        step: number,
        account: account.id,
        key: None,
        title: "Lunch".to_owned(),
        deed: Deed::Change,
        stands,
        guests: 0,
        needed_by: Vec::new(),
        told: ToldGuests::default(),
        told_before: ToldGuests::default(),
        moved: None,
    }
}

fn empty(view: View) -> ShownView {
    shown(view, &week(), Vec::new(), Room::Lines(5))
}

#[test]
fn every_trouble_has_its_words() {
    let mut run = Run::new();
    for (trouble, state, words) in [
        (
            Trouble::Offline,
            "offline",
            "Offline · changes are kept and sync when you're back",
        ),
        (
            Trouble::SignInAgain,
            "needs-sign-in",
            "Work needs you to sign in again",
        ),
        (
            Trouble::KeyringLocked,
            "problem",
            "Unlock your system's keyring to update Work",
        ),
        (
            Trouble::Forbidden,
            "problem",
            "Work doesn't let my-mail use its calendar: your organisation decides that",
        ),
        (
            Trouble::NoAnswer,
            "problem",
            "Couldn't update the calendars of Work",
        ),
    ] {
        let work = AccountStatus {
            trouble: Some(trouble),
            ..fine(&run.work)
        };
        run.status(vec![work, fine(&run.home)]);
        assert_eq!(run.said(), (state, words.to_owned(), String::new()));
        let signs_in = face(&mut run.view).sign_in_account;
        assert_eq!(signs_in.is_empty(), state != "needs-sign-in");
    }
    // One without a calendar is nothing to alarm anybody with.
    let none = AccountStatus {
        trouble: Some(Trouble::NoCalendar),
        ..fine(&run.work)
    };
    run.status(vec![none]);
    assert_eq!(run.said().0, "synced");
}

#[test]
fn it_counts_only_while_the_calendar_is_shown() {
    let mut run = Run::new();
    let offline = AccountStatus {
        trouble: Some(Trouble::Offline),
        waiting: 2,
        ..fine(&run.work)
    };
    run.status(vec![offline]);
    run.show(empty(View::Week));
    let failed = change(1, &run.work, Stands::Failed(WhyNot::Refused));
    assert!(run.hear(CalendarEvent::Changes(vec![failed])));
    assert_eq!(run.said().0, "offline");
    assert_eq!(run.said().2, "2 changes waiting · 1 change not saved");
    run.view.set_calendar_shown(false);
    run.view.set_agenda_text(None);
    let mail = face(&mut run.view);
    assert_eq!((mail.state, mail.waiting_text.as_str()), ("synced", ""));
    assert_eq!(mail.folder_text, "Inbox · 214 messages, 7 unread");
    // The core tells the rest anew; which changes failed it tells only when that is another.
    run.view.set_calendar_shown(true);
    let again = run.said();
    assert_eq!(
        (again.0, again.2.as_str()),
        ("synced", "1 change not saved")
    );
}

/// The user waits for the question, so it stands before everything else and is said once.
#[test]
fn a_move_that_is_looked_into_is_said_where_the_user_is() {
    const CHECKING: &str = "Checking what comes along…";
    let now = Timestamp::from_unix_millis(NOW);
    let clock = std::time::Instant::now();
    let mut run = Run::new();
    let signed_out = AccountStatus {
        trouble: Some(Trouble::SignInAgain),
        ..fine(&run.work)
    };
    run.status(vec![signed_out]);
    let (before, said) = run.view.face(now, clock);
    assert_eq!(before.state, "needs-sign-in");
    assert!(said.is_some() && !before.sign_in_account.is_empty());
    run.view.set_checking(true);
    let (face, said) = run.view.face(now, clock);
    assert_eq!((face.state, face.text.as_str()), ("syncing", CHECKING));
    assert_eq!(said.as_deref(), Some(CHECKING));
    assert_eq!(face.sign_in_account, "", "no button of something else");
    assert_eq!(run.view.face(now, clock).1, None);
    // What was so before is no news afterwards.
    run.view.set_checking(false);
    assert_eq!(run.view.face(now, clock), (before, None));
    // The next move is said again, and none in the mail.
    run.view.set_checking(true);
    assert_eq!(run.view.face(now, clock).1.as_deref(), Some(CHECKING));
    run.view.set_calendar_shown(false);
    let (face, said) = run.view.face(now, clock);
    assert_eq!(face.state, "synced");
    assert_ne!(said.as_deref(), Some(CHECKING));
}

#[test]
fn the_most_pressing_is_said_and_the_calendar_before_the_mail() {
    let mut run = Run::new();
    let of = |account: &AccountSummary, trouble| AccountStatus {
        trouble: Some(trouble),
        ..fine(account)
    };
    let (work, home) = (run.work.clone(), run.home.clone());
    run.status(vec![
        of(&work, Trouble::NoAnswer),
        of(&home, Trouble::SignInAgain),
    ]);
    assert_eq!(run.said().1, "Personal needs you to sign in again");
    // The mail of one can't be saved, and the calendar of the other isn't allowed: nothing can be done about that here.
    let problem = Activity::Problem {
        kind: my_mail_core::ProblemKind::Storage,
        details: String::new(),
        retry_at: None,
    };
    run.view.apply(&sync(&home, activity(problem)));
    run.status(vec![of(&work, Trouble::Forbidden)]);
    assert!(run.said().1.starts_with("Couldn't save mail"));
    run.status(vec![of(&work, Trouble::NoAnswer)]);
    assert_eq!(run.said().1, "Couldn't update the calendars of Work");
    // Of an account that is gone nothing is said.
    run.view.apply(&Event::Accounts(vec![home.clone()]));
    run.view.apply(&sync(&home, activity(Activity::UpToDate)));
    assert_eq!(run.said().0, "synced");
}

#[test]
fn the_first_load_counts_the_calendars() {
    let mut run = Run::new();
    let (work, home) = (run.work.clone(), run.home.clone());
    let first = AccountStatus {
        is_reading: true,
        is_first_load: true,
        synced_at: None,
        ..fine(&work)
    };
    run.status(vec![first]);
    let plain = "Getting your calendars… · Work";
    assert_eq!(run.said().1, plain);
    let hidden = ListedCalendar {
        is_hidden: true,
        ..listed(5, &work)
    };
    let going = ListedCalendar {
        is_going: true,
        ..listed(6, &work)
    };
    let mut calendars: Vec<_> = (1..=4).map(|number| listed(number, &work)).collect();
    calendars.extend([hidden, going, listed(7, &home)]);
    run.list(calendars);
    for (missing, words) in [
        (vec![1, 2, 3, 4, 7], format!("{plain}, 1 of 4")),
        (vec![2, 3, 4], format!("{plain}, 2 of 4")),
        (vec![4], format!("{plain}, 4 of 4")),
        (Vec::new(), plain.to_owned()),
    ] {
        run.show(ShownView {
            not_here: missing.into_iter().map(id).collect(),
            ..empty(View::Week)
        });
        let (state, text, _) = run.said();
        assert_eq!((state, text), ("first-load", words));
    }
}

#[test]
fn it_is_as_new_as_the_calendar_read_longest_ago() {
    let mut run = Run::new();
    let old = AccountStatus {
        synced_at: Some(Timestamp::from_unix_millis(NOW - 5 * 60_000)),
        ..fine(&run.work)
    };
    let new = fine(&run.home);
    run.status(vec![new, old]);
    assert_eq!(run.said().1, "Synced 5 min ago");
    let reading = AccountStatus {
        is_reading: true,
        ..old
    };
    run.status(vec![new, reading]);
    let (state, text, _) = run.said();
    assert_eq!((state, text.as_str()), ("syncing", "Syncing…"));
}

#[test]
fn a_view_with_nothing_in_it_is_said() {
    let mut run = Run::new();
    let (work, home) = (run.work.clone(), run.home.clone());
    run.status(vec![fine(&work), fine(&home)]);
    let today = "Today · 5 meetings";
    for (view, words) in [
        (empty(View::Week), "Nothing this week"),
        (empty(View::WorkWeek), "Nothing this week"),
        (empty(View::Month), "Nothing this month"),
        (empty(View::Day), today),
        (empty(View::Agenda), today),
        (
            ShownView {
                rows: vec![row(1, "Lunch", timed(17, 12, 1))],
                ..empty(View::Week)
            },
            today,
        ),
        // Nobody knows yet.
        (
            ShownView {
                known: Known::Loading,
                ..empty(View::Week)
            },
            today,
        ),
        (
            ShownView {
                not_here: vec![id(1)],
                ..empty(View::Week)
            },
            today,
        ),
    ] {
        run.show(view);
        assert_eq!(face(&mut run.view).folder_text, words);
    }
}

#[test]
fn what_cannot_be_sent_now_is_counted_once() {
    let mut run = Run::new();
    let (work, home) = (run.work.clone(), run.home.clone());
    let on_its_way = |retry_at| Stands::OnItsWay {
        undo_until: None,
        retry_at,
    };
    let later = on_its_way(Some(Timestamp::from_unix_millis(NOW)));
    let changes = vec![
        change(1, &work, later),
        change(2, &home, later),
        change(3, &home, on_its_way(None)),
        change(4, &home, Stands::Failed(WhyNot::NoRoom)),
        change(5, &home, Stands::Failed(WhyNot::Refused)),
    ];
    assert!(run.hear(CalendarEvent::Changes(changes)));
    let stuck = AccountStatus {
        trouble: Some(Trouble::NoAnswer),
        waiting: 1,
        ..fine(&work)
    };
    let goes = AccountStatus {
        waiting: 2,
        ..fine(&home)
    };
    run.status(vec![stuck, goes]);
    assert_eq!(run.said().2, "2 changes waiting · 2 changes not saved");
    // The mail's are among them while they can't be sent either.
    run.view.set_waiting(3);
    assert_eq!(run.said().2, "5 changes waiting · 2 changes not saved");
    assert!(run.hear(CalendarEvent::Changes(Vec::new())));
    run.view.set_waiting(0);
    run.status(vec![fine(&work), goes]);
    assert_eq!(run.said().2, "");
}

#[test]
fn what_says_nothing_of_it_is_not_taken() {
    let mut run = Run::new();
    for event in [
        CalendarEvent::Missed(Vec::new()),
        CalendarEvent::After(Vec::new()),
        CalendarEvent::NothingToDo { request: 1 },
    ] {
        assert!(!run.hear(event));
    }
}
