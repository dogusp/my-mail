//! Settings → Calendar. The desktop's week begins on Monday, and the first mailbox says when one works.

use my_mail_core::calendar::{CalendarRights, Look, Offers, Shape};
use my_mail_core::{AccountId, AccountKind, Zone};

use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, american, calendar as clock};
use super::*;

/// What counts for somebody who set nothing: Monday to Friday, 08:00 to 17:00.
pub(in crate::bridge) fn preferences() -> Preferences {
    let week = WorkWeek::default();
    Preferences {
        week_starts: RepeatDay::Monday,
        desktop_starts: RepeatDay::Monday,
        works: week.works,
        hours: WorkHours {
            from: 480,
            until: 1020,
        },
        from_mailbox: None,
        week_numbers: true,
        second_zone: None,
        reminder: Some(15),
        online: true,
    }
}

struct Run {
    view: CalendarSettingsView,
    settings: CalendarSettings,
    work: AccountId,
}

impl Run {
    /// Two accounts: "Work" with a calendar, one that is only read and one that is being deleted; "Personal" with its own.
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let listed = |raw, account, name: &str, add, is_for_new, is_going| ListedCalendar {
            id: CalendarId::from_raw(raw).expect("a calendar"),
            account,
            name: name.to_owned(),
            look: Look {
                swatch: 0,
                shape: Shape::Square,
            },
            is_hidden: false,
            is_main: false,
            is_opened: false,
            colleague: None,
            is_closed: false,
            waits: false,
            is_going,
            rights: CalendarRights {
                add,
                ..CalendarRights::default()
            },
            offers: Offers {
                is_for_new,
                ..Offers::default()
            },
        };
        let calendars = vec![
            listed(1, work.id, "Calendar", true, false, false),
            listed(2, work.id, "Holidays", false, false, false),
            listed(3, work.id, "Old", true, false, true),
            listed(4, home.id, "Calendar", true, true, false),
        ];
        let mut view = CalendarSettingsView::default();
        let id = work.id;
        assert!(view.apply(&Event::Accounts(vec![work, home])));
        assert!(view.apply(&Event::Calendar(CalendarEvent::Calendars(calendars))));
        assert!(
            view.apply(&Event::Calendar(CalendarEvent::Preferences(Box::new(
                preferences()
            ))))
        );
        Self {
            view,
            settings: CalendarSettings::default(),
            work: id,
        }
    }

    fn face(&self) -> Face {
        self.view.face(&self.settings, &clock(NOW))
    }

    fn tell(&mut self, told: Preferences) {
        let event = Event::Calendar(CalendarEvent::Preferences(Box::new(told)));
        assert!(self.view.apply(&event));
    }

    fn change(&mut self, change: Option<CalendarChange>) {
        self.settings = self.settings.after(change.expect("a change"));
    }

    fn toggle(&mut self, index: i32) -> bool {
        let change = self.view.toggle_day(index, &self.settings);
        let is_one = change.is_some();
        if is_one {
            self.change(change);
        }
        is_one
    }

    fn type_hours(&mut self, end: HoursEnd, text: &str) -> bool {
        let change = self.view.type_hours(end, text, &self.settings);
        let is_one = change.is_some();
        if is_one {
            self.change(change);
        }
        is_one
    }

    /// Whether each day of the week is worked on, in the order it is shown.
    fn works(&self) -> Vec<bool> {
        self.face().days.0.iter().map(|day| day.on).collect()
    }
}

fn letters(face: &Face) -> String {
    face.days.0.iter().map(|day| day.letter).collect()
}

#[test]
fn what_counts_where_nothing_was_set() {
    let face = Run::new().face();
    assert_eq!(
        face.week_starts,
        ["As on your desktop: Monday", "Monday", "Saturday", "Sunday"]
    );
    assert_eq!((face.week_start, letters(&face).as_str()), (0, "MTWTFSS"));
    assert_eq!(face.days.0[5].name, "Saturday");
    let on: Vec<bool> = face.days.0.iter().map(|day| day.on).collect();
    assert_eq!(on, [true, true, true, true, true, false, false]);
    assert_eq!(
        (face.from_text.as_str(), face.until_text.as_str()),
        ("08:00", "17:00")
    );
    assert!(face.week_numbers && face.online && face.hours_problem.is_empty());
    assert_eq!(face.zone_text, "None");
    // Only calendars that take events and stay.
    assert_eq!(face.calendars, ["Work · Calendar", "Personal · Calendar"]);
    assert_eq!(face.calendar, 1);
    let reminder = usize::try_from(face.reminder).expect("one is chosen");
    assert_eq!(face.reminders[reminder], "15 minutes before");
    assert_eq!(face.reminders.len(), REMINDERS.len());
    assert_eq!(face.mailbox_text, "");
}

#[test]
fn nothing_was_told_yet() {
    let view = CalendarSettingsView::default();
    let face = view.face(&CalendarSettings::default(), &american(NOW));
    assert_eq!(letters(&face), "MTWTFSS");
    assert_eq!(
        (face.from_text.as_str(), face.until_text.as_str()),
        ("8:00 AM", "5:00 PM")
    );
    assert_eq!((face.calendars.len(), face.calendar), (0, -1));
}

#[test]
fn the_week_begins_when_the_user_says() {
    let mut run = Run::new();
    let of = |index, settings: &CalendarSettings| CalendarSettingsView::week_start(index, settings);
    run.change(of(3, &run.settings));
    let face = run.face();
    assert_eq!((face.week_start, letters(&face).as_str()), (3, "SMTWTFS"));
    assert!(!face.days.0[0].on && face.days.0[1].on);
    // Back to the desktop's.
    run.change(of(0, &run.settings));
    assert_eq!(run.settings.week_starts, None);
    assert_eq!(run.face().week_start, 0);
    assert_eq!(of(4, &run.settings), None);
    assert_eq!(of(-1, &run.settings), None);

    // A day that was set elsewhere is in the list as long as it counts.
    run.settings.week_starts = Some(RepeatDay::Wednesday);
    let face = run.face();
    assert_eq!(
        face.week_starts.last().map(String::as_str),
        Some("Wednesday")
    );
    assert_eq!((face.week_start, letters(&face).as_str()), (4, "WTFSSMT"));
    assert_eq!(
        of(4, &run.settings),
        Some(CalendarChange::WeekStarts(Some(RepeatDay::Wednesday)))
    );
}

#[test]
fn the_desktop_s_week_is_said() {
    let mut run = Run::new();
    run.tell(Preferences {
        week_starts: RepeatDay::Sunday,
        desktop_starts: RepeatDay::Sunday,
        week_numbers: false,
        ..preferences()
    });
    let face = run.face();
    assert_eq!(face.week_starts[0], "As on your desktop: Sunday");
    assert_eq!(letters(&face), "SMTWTFS");
    assert!(
        !face.week_numbers,
        "on at first only where weeks begin on Monday"
    );
    run.change(Some(CalendarChange::WeekNumbers(true)));
    assert!(run.face().week_numbers);
}

#[test]
fn the_days_one_works_on() {
    let mut run = Run::new();
    assert!(run.toggle(5));
    assert_eq!(run.works(), [true, true, true, true, true, true, false]);
    for day in 0..5 {
        assert!(run.toggle(day));
    }
    assert_eq!(
        run.works(),
        [false, false, false, false, false, true, false]
    );
    assert!(!run.toggle(5), "the last one stays");
    assert_eq!(
        run.works(),
        [false, false, false, false, false, true, false]
    );
    assert!(!run.toggle(7) && !run.toggle(-1));
    // The place is that of the week as it is shown.
    run.settings.week_starts = Some(RepeatDay::Sunday);
    assert!(run.toggle(0));
    let works = run.settings.works.expect("they were set");
    assert!(works.has(RepeatDay::Sunday) && works.has(RepeatDay::Saturday));
    assert!(!works.has(RepeatDay::Monday));
}

#[test]
fn the_hours_are_typed() {
    let mut run = Run::new();
    assert!(!run.type_hours(HoursEnd::From, ""));
    assert!(!run.type_hours(HoursEnd::From, "later"));
    assert!(
        run.face().hours_problem.is_empty(),
        "it is still being typed"
    );
    assert!(run.type_hours(HoursEnd::From, "7"));
    let hours = |from, until| Some(WorkHours { from, until });
    assert_eq!(run.settings.hours, hours(420, 1020));
    // An end before the start changes nothing, and waits for the other time.
    assert!(!run.type_hours(HoursEnd::Until, "6"));
    let face = run.face();
    assert_eq!(face.hours_problem, "The end is before the start.");
    assert_eq!(
        (face.from_text.as_str(), face.until_text.as_str()),
        ("07:00", "06:00")
    );
    assert_eq!(run.settings.hours, hours(420, 1020));
    assert!(run.type_hours(HoursEnd::From, "5:30"));
    assert_eq!(run.settings.hours, hours(330, 360));
    assert!(run.face().hours_problem.is_empty());
    // The same time is no hours at all; midnight is the end of the day.
    assert!(!run.type_hours(HoursEnd::Until, "5:30"));
    assert!(run.type_hours(HoursEnd::Until, "0:00"));
    assert_eq!(run.settings.hours, hours(330, 1440));
    assert_eq!(run.face().until_text, "00:00");
    // What made no sense is forgotten with the page.
    assert!(!run.type_hours(HoursEnd::Until, "4"));
    run.view.turned();
    assert!(run.face().hours_problem.is_empty());
    assert_eq!(run.face().until_text, "00:00");
}

#[test]
fn hours_from_the_mailbox() {
    let mut run = Run::new();
    run.tell(Preferences {
        hours: WorkHours {
            from: 540,
            until: 1050,
        },
        from_mailbox: Some(run.work),
        ..preferences()
    });
    let face = run.face();
    assert_eq!(
        (face.from_text.as_str(), face.until_text.as_str()),
        ("09:00", "17:30")
    );
    assert_eq!(face.mailbox_text, "From your mailbox, alex@example.com");
    // An account that has gone meanwhile has no name.
    run.tell(Preferences {
        from_mailbox: Some(AccountId::random()),
        ..preferences()
    });
    assert_eq!(run.face().mailbox_text, "");
}

#[test]
fn the_second_time_zone() {
    let mut run = Run::new();
    assert_eq!(CalendarSettingsView::zone("no zone!"), None);
    run.change(CalendarSettingsView::zone("America/New_York"));
    assert_eq!(
        run.face().zone_text,
        "None",
        "until the core knows its city"
    );
    run.tell(Preferences {
        second_zone: Some(Zone {
            id: "America/New_York".to_owned(),
            city: "New York".to_owned(),
            offset_minutes: -300,
            is_computers: false,
            is_mailboxes: false,
        }),
        ..preferences()
    });
    assert_eq!(run.face().zone_text, "New York");
    run.change(CalendarSettingsView::zone(""));
    assert_eq!(run.settings.second_zone, None);
    assert_eq!(run.face().zone_text, "None", "at once");
}

#[test]
fn what_a_new_event_begins_with() {
    let run = Run::new();
    assert_eq!(run.view.calendar(0), CalendarId::from_raw(1));
    assert_eq!(run.view.calendar(1), CalendarId::from_raw(4));
    assert_eq!(run.view.calendar(2), None);
    assert_eq!(run.view.calendar(-1), None);
    let reminder = CalendarSettingsView::reminder;
    assert_eq!(reminder(0), Some(CalendarChange::Reminder(REMINDERS[0])));
    assert_eq!(reminder(-1), None);
    let last = i32::try_from(REMINDERS.len()).unwrap();
    assert_eq!(reminder(last), None);
}

#[test]
fn what_is_none_of_its_business() {
    let mut run = Run::new();
    assert!(
        !run.view
            .apply(&Event::Calendar(CalendarEvent::Zones(Vec::new())))
    );
}
