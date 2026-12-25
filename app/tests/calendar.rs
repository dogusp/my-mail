//! One's own calendars end to end, on a desk of its own ([`desk`]) with the fake Microsoft Graph: what the server has is read, kept
//! and drawn; what is changed there comes, also while my-mail is offline or starts again. Nothing here reaches the screen of whoever
//! runs the tests.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::pointer::Eyes;
use desk::{App, Desk, first_sign_in, keysym};
use my_mail_model::{Day, Timestamp};
use serde_json::{Value, json};

const F2: u32 = 0xffbf;

/// The day `after` days from today where the app is, as Graph writes it: around midnight UTC has another one.
fn day(after: u32) -> String {
    let date = std::process::Command::new("date")
        .args(["-d", &format!("{after} days"), "+%F"])
        .output()
        .expect("date runs");
    String::from_utf8(date.stdout).unwrap().trim().to_owned()
}

fn event(title: &str, from: &str, until: &str) -> Value {
    json!({
        "subject": title,
        "start": {"dateTime": format!("{}T{from}:00", day(0)), "timeZone": "UTC"},
        "end": {"dateTime": format!("{}T{until}:00", day(0)), "timeZone": "UTC"},
        "showAs": "busy",
    })
}

/// Two calendars with a meeting, one nobody has answered yet, and a day.
fn fill(desk: &Desk) {
    let mut mailbox = desk.graph.mailbox();
    let book = mailbox.calendar();
    book.put("c-main", &event("Weekly stand-up", "09:00", "10:00"));
    let mut open = event("Offer for the workshop", "11:00", "12:30");
    open["isOrganizer"] = json!(false);
    open["responseStatus"] = json!({"response": "notResponded"});
    open["organizer"] =
        json!({"emailAddress": {"name": "Priya Raman", "address": "priya@example.com"}});
    open["attendees"] =
        json!([{"type": "required", "emailAddress": {"name": "Me", "address": "me@example.com"}}]);
    book.put("c-main", &open);
    book.add_calendar("c-team", "Team events", "me@example.com", true);
    book.put(
        "c-team",
        &json!({
            "subject": "Release day",
            "isAllDay": true,
            "start": {"dateTime": format!("{}T00:00:00", day(0)), "timeZone": "UTC"},
            "end": {"dateTime": format!("{}T00:00:00", day(1)), "timeZone": "UTC"},
            "showAs": "free",
        }),
    );
}

fn view(app: &mut App, number: u8) {
    app.press(&[keysym::CONTROL, keysym::ALT, u32::from(number)]);
}

#[test]
fn ones_own_events() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    fill(&desk);
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);

    app.press(&[keysym::DOWN]);
    app.expect("message selected row=0");
    // Ctrl+2 is the calendar, at the work week. The week has today in it, whatever day that is.
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    view(&mut app, b'3');
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=3");
    // What a screen reader hears of an event is what stands there, with how it is meant. The hours show a part of the day only,
    // whenever this runs; a month shows all of it.
    desk.wait_until("the day's bar", |desk| eyes.sees(desk, "Release day"));
    view(&mut app, b'4');
    app.expect("calendar shown state=\"ready\" view=\"month\"");
    for words in [
        "Weekly stand-up",
        "Not answered. Offer for the workshop",
        "Free. Release day",
    ] {
        desk.wait_until(words, |desk| eyes.sees(desk, words));
    }

    // Mail is out of reach behind it: Delete leaves the message that was selected there alone.
    app.press(&[keysym::DELETE]);

    // Somebody changes the calendar elsewhere: F9 brings it.
    {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        book.put("c-team", &event("Budget check", "14:00", "14:30"));
    }
    app.press(&[keysym::F9]);
    desk.wait_until("the new event", |desk| eyes.sees(desk, "Budget check"));
    view(&mut app, b'3');
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=4");
    // A letter begins an event, and Escape leaves nothing of it.
    app.type_text("a");
    app.focus("quickTitle");
    app.press(&[keysym::ESCAPE]);
    app.focus("calendarHours");
    app.quit();
    let mut mailbox = desk.graph.mailbox();
    assert_eq!(mailbox.calendar().subjects("c-main").len(), 2);
    assert_eq!(mailbox.messages.len(), 3);
    assert!(
        mailbox
            .messages
            .values()
            .all(|message| message.folder == "f-inbox")
    );
    drop(mailbox);

    // What was read is there again before any server is asked.
    desk.network(false);
    let mut app = desk.app();
    app.focus("messageList");
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    view(&mut app, b'3');
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=4");
    view(&mut app, b'4');
    desk.wait_until("the kept events", |desk| eyes.sees(desk, "Budget check"));
    app.quit();
}

/// The calendars in the left pane with the keyboard only: one is hidden, shown again and named anew, a new one is made, and one is deleted with
/// its events after the question. The server hears of all but the first.
#[test]
fn ones_own_calendars() {
    let Some(desk) = Desk::new() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        book.put("c-main", &event("Weekly stand-up", "09:00", "10:00"));
        book.add_calendar("c-team", "Team events", "me@example.com", true);
        book.put("c-team", &event("Budget check", "14:00", "14:30"));
    }
    let mut app = desk.app_at_noon();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    view(&mut app, b'3');
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=2");
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("newEvent");
    for part in [
        "smallMonthPrevious",
        "smallMonthNext",
        "smallMonthDays",
        "calendarList",
    ] {
        app.press(&[keysym::TAB]);
        app.focus(part);
    }
    // The account, its main calendar, the other one.
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::SPACE]);
    app.expect_each(&[
        "calendars shown rows=3 hidden=1",
        "calendar shown state=\"ready\" view=\"week\" pieces=1",
    ]);
    app.press(&[keysym::SPACE]);
    app.expect_each(&[
        "calendars shown rows=3 hidden=0",
        "calendar shown state=\"ready\" view=\"week\" pieces=2",
    ]);

    app.press(&[F2]);
    app.focus("renameInput");
    app.type_text("everybody");
    app.press(&[keysym::RETURN]);
    app.focus("calendarList");
    let named = |name: &'static str| {
        move |desk: &Desk| desk.graph.mailbox().calendar().named(name).is_some()
    };
    desk.wait_until("the new name", named("everybody"));

    app.press(&[keysym::HOME]);
    app.press(&[keysym::MENU]);
    app.focus("menu-new");
    app.press(&[keysym::RETURN]);
    app.focus("renameInput");
    app.type_text("rowing");
    app.press(&[keysym::RETURN]);
    app.focus("calendarList");
    desk.wait_until("the new calendar", named("rowing"));

    // The question begins at Cancel, which changes nothing.
    for button in ["confirmCancel", "confirmAct"] {
        app.press(&[keysym::HOME]);
        app.press(&[keysym::DOWN]);
        app.press(&[keysym::DOWN]);
        app.press(&[keysym::DELETE]);
        app.focus("confirmCancel");
        if button == "confirmAct" {
            app.press(&[keysym::TAB]);
            app.focus(button);
        }
        app.press(&[keysym::RETURN]);
        app.focus("calendarList");
    }
    desk.wait_until("it is deleted", |desk| !named("everybody")(desk));
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=1");
    app.quit();
    let mut mailbox = desk.graph.mailbox();
    let book = mailbox.calendar();
    assert!(book.named("rowing").is_some());
    assert_eq!(book.subjects("c-main"), ["Weekly stand-up"]);
    assert_eq!(book.subjects("c-team"), [] as [String; 0]);
}

/// A colleague's calendar with the keyboard only: the browser is asked once, the calendar comes into the list with its events, is only shown
/// again when it is asked for a second time, and is taken out with Delete.
#[test]
fn a_colleagues_calendar() {
    let Some(desk) = Desk::new() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        book.put("c-main", &event("Weekly stand-up", "09:00", "10:00"));
        book.add_colleague("lena@example.com", false);
        book.put(
            "c-of-lena@example.com",
            &event("Her review", "14:00", "14:30"),
        );
    }
    let mut app = desk.app_at_noon();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    view(&mut app, b'3');
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=1");
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("newEvent");
    for part in [
        "smallMonthPrevious",
        "smallMonthNext",
        "smallMonthDays",
        "calendarList",
    ] {
        app.press(&[keysym::TAB]);
        app.focus(part);
    }
    let ask = |app: &mut App| {
        app.press(&[keysym::HOME]);
        app.press(&[keysym::MENU]);
        app.focus("menu-new");
        app.press(&[keysym::DOWN]);
        app.focus("menu-shared");
        app.press(&[keysym::RETURN]);
        app.expect("shared calendar shown state=\"form\"");
        app.focus("fieldInput");
        app.type_text("lena");
        app.press(&[keysym::SHIFT, u32::from(b'2')]);
        app.type_text("example.com");
        app.press(&[keysym::RETURN]);
    };
    let before = desk.opened().len();
    ask(&mut app);
    app.expect("shared calendar shown state=\"waiting\"");
    app.expect_each(&[
        "shared calendar shown state=\"\"",
        "focus moved item=calendarList ",
        "calendars shown rows=3 hidden=0",
        "calendar shown state=\"ready\" view=\"week\" pieces=2",
    ]);
    let opened = desk.opened();
    assert_eq!(opened.len(), before + 1);
    assert!(opened[before].1.contains("Calendars.ReadWrite.Shared"));

    // It is there: no browser, no second row, and its row has the keyboard.
    ask(&mut app);
    app.expect_each(&[
        "shared calendar shown state=\"\"",
        "focus moved item=calendarList ",
        "row of a calendar wanted row=2",
    ]);
    assert_eq!(desk.opened().len(), before + 1);
    app.press(&[keysym::DELETE]);
    app.expect_each(&[
        "calendars shown rows=2 hidden=0",
        "calendar shown state=\"ready\" view=\"week\" pieces=1",
    ]);
    app.quit();
}

/// Events are looked for with the keyboard only: in every calendar, in one of them, and left with Escape and by going to another view.
#[test]
fn events_are_found_and_left_again() {
    let Some(desk) = Desk::new() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        book.put("c-main", &event("Weekly stand-up", "09:00", "10:00"));
        book.put("c-main", &event("Budget review", "11:00", "11:30"));
        book.add_calendar("c-team", "Team events", "me@example.com", true);
        book.put("c-team", &event("Budget check", "14:00", "14:30"));
    }
    let mut app = desk.app_at_noon();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    view(&mut app, b'3');
    app.expect("calendar shown state=\"ready\" view=\"week\" pieces=3");
    let search = |app: &mut App| {
        app.press(&[keysym::CONTROL, u32::from(b'e')]);
        app.focus("searchBoxField");
        app.type_text("budget");
        app.expect("events found shown found=2 filters=0");
        app.press(&[keysym::DOWN]);
        app.focus("agendaControl");
    };
    search(&mut app);
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("filter-calendar");
    app.press(&[keysym::SPACE]);
    app.focus("choice0");
    app.press(&[keysym::DOWN]);
    app.focus("choice1");
    app.press(&[keysym::RETURN]);
    app.focus("filter-calendar");
    app.expect("events found shown found=1 filters=1");
    app.press(&[keysym::ESCAPE]);
    app.focus("calendarHours");

    // The filter has gone with the search; another view ends it too.
    search(&mut app);
    app.press(&[keysym::DOWN]);
    view(&mut app, b'1');
    app.expect("calendar shown state=\"ready\" view=\"day\"");
    app.focus("calendarHours");

    // What was looked for is nobody's business.
    app.drain();
    let told = app
        .seen
        .iter()
        .find(|line| line.to_lowercase().contains("budget"));
    assert_eq!(told, None, "the log says it");
    app.quit();
}

/// Tab until the keyboard is on `item`.
fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        if app
            .expect("focus moved item=")
            .contains(&format!("item={item} "))
        {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}

/// Settings → Calendar with the keyboard on the sections.
fn open_calendar_settings(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..4 {
        app.press(&[keysym::DOWN]);
    }
    app.expect("settings section shown section=\"Calendar\"");
}

/// Settings → Calendar with the keyboard only: another first day, no numbers of the weeks and a second time zone, which are there after a
/// restart.
#[test]
fn the_week_is_the_user_s() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app_at_noon();
    first_sign_in(&desk, &mut app);
    open_calendar_settings(&mut app);
    tab_to(&mut app, "weekStart");
    app.press(&[keysym::RETURN]);
    app.expect("kind=MenuItem");
    // As on the desktop, Monday, Saturday, Sunday.
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    app.press(&[keysym::RETURN]);
    app.expect("calendar settings shown week_start=3 ");
    // The numbers follow the desktop, whatever its week is: they are turned the other way.
    tab_to(&mut app, "weekNumbers");
    app.press(&[keysym::SPACE]);
    let line = app.expect("calendar settings shown week_start=3 ");
    let numbers = if line.contains("week_numbers=true") {
        "week_numbers=true"
    } else {
        "week_numbers=false"
    };
    tab_to(&mut app, "secondZone");
    app.press(&[keysym::RETURN]);
    app.focus("zoneField");
    app.type_text("tokyo");
    // One's own at the beginning, and an answer for each letter.
    for _ in 0..6 {
        app.expect("second time zones found");
    }
    app.press(&[keysym::RETURN]);
    let kept = format!("calendar settings shown week_start=3 {numbers} second_zone=true");
    app.expect(&kept);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.quit();

    let mut app = desk.app_at_noon();
    app.focus("messageList");
    open_calendar_settings(&mut app);
    app.expect(&kept);
    app.quit();
}

/// The time so many seconds from now, as Graph writes it.
fn at(after: i64) -> Value {
    let seconds = Timestamp::now().unix_millis().div_euclid(1000) + after;
    let (days, clock) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let day = Day::from_epoch_days(days).unwrap();
    let (hour, minute, second) = (clock / 3600, clock / 60 % 60, clock % 60);
    json!({"dateTime": format!("{day}T{hour:02}:{minute:02}:{second:02}"), "timeZone": "UTC"})
}

/// Half an hour, so many seconds from now, that reminds a quarter of an hour before.
fn reminds(title: &str, after: i64) -> Value {
    json!({
        "subject": title, "start": at(after), "end": at(after + 1800), "showAs": "busy",
        "isReminderOn": true, "reminderMinutesBeforeStart": 15,
    })
}

/// Another event at the server, and F9 to hear of it.
fn comes(desk: &Desk, app: &App, event: &Value) {
    desk.graph.mailbox().calendar().put("c-main", event);
    app.press(&[keysym::F9]);
}

/// The calendar's left pane and the reminders, with the keyboard only: the day a week on by the small month, a reminder put off, and one that
/// came while my-mail was closed.
#[test]
fn the_small_month_and_the_reminders() {
    let Some(desk) = Desk::new() else {
        return;
    };
    // There is a calendar.
    desk.graph.mailbox().calendar();
    let mut app = desk.app_at_noon();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::CONTROL, u32::from(b'2')]);
    app.focus("calendarHours");
    view(&mut app, b'1');
    app.expect("calendar shown state=\"ready\" view=\"day\" pieces=0");

    comes(&desk, &app, &reminds("Weekly stand-up", 600));
    app.expect_each(&[
        "calendar shown state=\"ready\" view=\"day\" pieces=1",
        "next meeting shown state=\"reminder\"",
    ]);
    // New event, the arrows of the month, its days; a week down there is nothing.
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("newEvent");
    for part in ["smallMonthPrevious", "smallMonthNext", "smallMonthDays"] {
        app.press(&[keysym::TAB]);
        app.focus(part);
    }
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect("calendar shown state=\"ready\" view=\"day\" pieces=0");
    // The reminder is on the card of this pane: it is put off for five minutes, and the meeting stands there again.
    for part in [
        "calendarList",
        "nextMeetingButton",
        "nextMeetingToday",
        "reminderSnooze",
    ] {
        app.press(&[keysym::TAB]);
        app.focus(part);
    }
    app.press(&[keysym::SPACE]);
    app.focus("snooze0");
    app.press(&[keysym::RETURN]);
    app.expect("next meeting shown state=\"meeting\"");

    // The keys of the calendar are its keys in this pane too.
    app.press(&[keysym::CONTROL, u32::from(b't')]);
    app.expect("calendar shown state=\"ready\" view=\"day\" pieces=1");
    let due = std::time::Instant::now() + std::time::Duration::from_secs(30);
    comes(&desk, &app, &reminds("Budget check", 15 * 60 + 30));
    app.expect("calendar shown state=\"ready\" view=\"day\" pieces=2");
    app.quit();

    // It comes due while my-mail is closed. The one that was put off is not in the list.
    std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
    let mut app = desk.app_at_noon();
    app.expect_each(&[
        "a list of reminders shown count=1",
        "focus moved item=messageList ",
    ]);
    // Backwards: the folders, the header, the list of reminders.
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("remindersGotIt");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "a list of reminders shown count=0",
        "focus moved item=messageList ",
    ]);
    app.quit();
}
