//! One event from its beginning to its end, on a desk of its own ([`desk`]) with the fake Microsoft Graph and with the keyboard only: it is
//! made, moved, named anew, taken to another calendar and deleted, and each of it can be taken back. A meeting is called off with a few
//! words, an invitation is answered, and what the server refuses is said.
//!
//! `MY_MAIL_PICTURES=<folder>` keeps a picture of each step, `MY_MAIL_THEME=dark` shows them dark.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::pointer::Eyes;
use desk::{App, Desk, first_sign_in, keysym};
use serde_json::{Value, json};

const F2: u32 = 0xffbf;
const SHIFT: u32 = keysym::SHIFT;
const CONTROL: u32 = keysym::CONTROL;

const fn key(letter: u8) -> u32 {
    letter as u32
}

/// Today where the app is.
fn today() -> String {
    let date = std::process::Command::new("date")
        .arg("+%F")
        .output()
        .expect("date runs");
    String::from_utf8(date.stdout).unwrap().trim().to_owned()
}

/// "today" or "tomorrow" as it is said: "Friday 18 December"; over the view it has its year.
fn spoken(day: &str, year: &str) -> String {
    let date = std::process::Command::new("date")
        .env("LC_ALL", "C")
        .args([format!("--date={day}"), format!("+%A %-d %B{year}")])
        .output()
        .expect("date runs");
    String::from_utf8(date.stdout).unwrap().trim().to_owned()
}

/// What a clock shows here when it is `time` in UTC, which the made-up events are in.
fn clock(time: &str) -> String {
    let shown = std::process::Command::new("date")
        .args([
            format!("--date={} {time} UTC", today()),
            "+%H:%M".to_owned(),
        ])
        .output()
        .expect("date runs");
    String::from_utf8(shown.stdout).unwrap().trim().to_owned()
}

fn event(title: &str, from: &str, until: &str) -> Value {
    json!({
        "subject": title,
        "start": {"dateTime": format!("{}T{from}:00", today()), "timeZone": "UTC"},
        "end": {"dateTime": format!("{}T{until}:00", today()), "timeZone": "UTC"},
        "showAs": "busy",
    })
}

fn person(name: &str, address: &str) -> Value {
    json!({"type": "required", "emailAddress": {"name": name, "address": address}})
}

/// The calendar with the day of today in it, and the keyboard in its hours.
fn begin(desk: &Desk, pieces: usize) -> App {
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    app.press(&[CONTROL, key(b'2')]);
    app.focus("calendarHours");
    app.press(&[CONTROL, keysym::ALT, key(b'1')]);
    app.expect(&format!(
        "calendar shown state=\"ready\" view=\"day\" pieces={pieces}"
    ));
    app
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

/// The one event of a calendar with this title, once it is as wanted.
fn at_the_server(desk: &Desk, calendar: &str, title: &str, is: impl Fn(&Value) -> bool) {
    desk.wait_until(&format!("{title:?} in {calendar}"), |desk| {
        let mut mailbox = desk.graph.mailbox();
        let found = mailbox.calendar().titled(calendar, title);
        matches!(found.as_slice(), [one] if is(one))
    });
}

fn subjects(desk: &Desk, calendar: &str) -> Vec<String> {
    desk.graph.mailbox().calendar().subjects(calendar)
}

/// What is typed with `Shift` on the desk's keyboard too: capitals and the colon.
fn types(app: &App, text: &str) {
    for letter in text.chars() {
        match letter {
            ':' => app.press(&[SHIFT, key(b';')]),
            ' ' => app.press(&[keysym::SPACE]),
            'A'..='Z' => app.press(&[SHIFT, u32::from(letter.to_ascii_lowercase())]),
            _ => app.type_text(letter.encode_utf8(&mut [0; 4])),
        }
    }
}

/// The keyboard goes to the first event of the day. The core chooses it: a key before that would be for the hour.
fn choose(app: &mut App) {
    app.drain();
    // It looks on from where the keys are, which is the present.
    app.press(&[keysym::HOME]);
    app.expect("Calendar.Chosen");
    app.press(&[CONTROL, key(b'.')]);
    app.expect("Calendar.Chosen");
}

fn starts(event: &Value, minutes: &str) -> bool {
    let start = event["start"]["dateTime"].as_str().unwrap();
    start.get(14..16) == Some(minutes)
}

#[test]
fn one_event_from_its_beginning_to_its_end() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    desk.graph
        .mailbox()
        .calendar()
        .add_calendar("c-team", "Team events", "me@example.com", true);
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = begin(&desk, 0);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));

    // A letter begins it, and what is typed names the time.
    types(&app, "L");
    app.focus("quickTitle");
    types(&app, "unch with Sam 12:00-13:00");
    sees("The time was read from what you typed. The title will be “Lunch with Sam”.");
    desk.picture("01-new-event");
    app.press(&[keysym::RETURN]);
    app.focus("calendarHours");
    sees("Saved “Lunch with Sam” for");
    desk.picture("02-saved");
    at_the_server(&desk, "c-main", "Lunch with Sam", |event| {
        starts(event, "00")
    });

    // A quarter of an hour later, and back again.
    choose(&mut app);
    app.press(&[CONTROL, SHIFT, keysym::DOWN]);
    desk.picture("03-moving");
    app.press(&[keysym::RETURN]);
    sees("Moved “Lunch with Sam” to");
    app.press(&[CONTROL, key(b'z')]);
    desk.wait_until("the toast is gone", |desk| {
        !eyes.sees(desk, "Moved “Lunch with Sam” to")
    });
    app.press(&[CONTROL, SHIFT, keysym::DOWN]);
    app.press(&[CONTROL, SHIFT, keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    at_the_server(&desk, "c-main", "Lunch with Sam", |event| {
        starts(event, "30")
    });

    // Another title, in its place.
    app.press(&[F2]);
    app.focus("renameInput");
    app.press(&[CONTROL, key(b'a')]);
    types(&app, "Late lunch");
    desk.picture("04-renaming");
    app.press(&[keysym::RETURN]);
    app.focus("calendarHours");
    sees("Saved “Late lunch”");
    at_the_server(&desk, "c-main", "Late lunch", |event| starts(event, "30"));

    // What it says, and to another calendar.
    app.press(&[keysym::RETURN]);
    sees("Late lunch");
    desk.picture("05-looking");
    app.press(&[keysym::ESCAPE]);
    app.focus("calendarHours");
    app.press(&[CONTROL, SHIFT, key(b'v')]);
    app.focus("targetField");
    types(&app, "team");
    desk.picture("06-to-a-calendar");
    app.press(&[keysym::RETURN]);
    sees("Moved “Late lunch” to");
    at_the_server(&desk, "c-team", "Late lunch", |event| starts(event, "30"));
    // It is made there first, and only then deleted here.
    desk.wait_until("it is gone from there", |desk| {
        subjects(desk, "c-main").is_empty()
    });

    // Deleted, taken back, and deleted for good.
    choose(&mut app);
    app.press(&[keysym::DELETE]);
    sees("Deleted “Late lunch”");
    desk.picture("07-deleted");
    app.press(&[CONTROL, key(b'z')]);
    app.expect("calendar shown state=\"ready\" view=\"day\" pieces=1");
    assert_eq!(subjects(&desk, "c-team"), ["Late lunch"]);
    choose(&mut app);
    app.press(&[keysym::DELETE]);
    desk.wait_until("it is deleted", |desk| subjects(desk, "c-team").is_empty());
    end(app);
}

#[test]
fn a_meeting_is_called_off_and_an_invitation_answered() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        let mut review = event("Design review", "09:00", "10:00");
        review["attendees"] = json!([
            person("Lena Fischer", "lena@example.com"),
            person("Sam Lee", "sam@example.com")
        ]);
        book.put("c-main", &review);
        let mut offer = event("Offer for the workshop", "11:00", "12:30");
        offer["isOrganizer"] = json!(false);
        offer["responseStatus"] = json!({"response": "notResponded"});
        offer["organizer"] =
            json!({"emailAddress": {"name": "Priya Raman", "address": "priya@example.com"}});
        offer["attendees"] = json!([person("Me", "me@example.com")]);
        book.put("c-main", &offer);
    }
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = begin(&desk, 2);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));

    // Going back changes nothing.
    choose(&mut app);
    app.press(&[keysym::DELETE]);
    app.focus("questionMessage");
    sees("2 people are told, and it leaves their calendars.");
    desk.picture("10-cancel");
    app.press(&[keysym::ESCAPE]);
    app.focus("calendarHours");
    app.press(&[keysym::DELETE]);
    app.focus("questionMessage");
    types(&app, "We are all away.");
    app.press(&[CONTROL, keysym::RETURN]);
    sees("Cancelling “Design review”: 2 people are told");
    desk.picture("11-cancelling");
    desk.wait_until("both are told", |desk| {
        let mut mailbox = desk.graph.mailbox();
        let mails = &mailbox.calendar().mails;
        let told = mails.iter().filter(|mail| {
            mail.kind == "cancellation" && mail.comment.contains("We are all away.")
        });
        told.count() == 2
    });
    assert_eq!(subjects(&desk, "c-main"), ["Offer for the workshop"]);

    // The invitation. Accept is the first button, and has the keys.
    choose(&mut app);
    app.press(&[keysym::RETURN]);
    sees("Priya Raman");
    // Enter opened it, and a second one that comes with it answers nobody: the product rests for 250 ms from here on.
    app.focus("action-accept");
    std::thread::sleep(std::time::Duration::from_millis(400));
    desk.picture("12-invitation");
    app.press(&[keysym::RETURN]);
    sees("Accepted “Offer for the workshop”. Priya Raman is told");
    desk.wait_until("Priya hears of it", |desk| {
        let mut mailbox = desk.graph.mailbox();
        mailbox.calendar().mailed("accepted") == ["priya@example.com"]
    });
    end(app);
}

/// The day that is shown goes along with an event that the keys take to another one, and comes back with it. A small panel that was closed
/// comes back with what was typed.
#[test]
fn what_the_keys_take_away_can_come_back() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    desk.graph
        .mailbox()
        .calendar()
        .put("c-main", &event("Site visit", "09:00", "10:00"));
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = begin(&desk, 1);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));

    // To the next day, which is shown before it is said, and back with Escape: the server hears nothing of it.
    let there = format!(
        "{}, {} to {}. Overlaps nothing.",
        spoken("tomorrow", ""),
        clock("09:00"),
        clock("10:00")
    );
    choose(&mut app);
    app.press(&[CONTROL, SHIFT, keysym::RIGHT]);
    eyes.hears(&there);
    desk.picture("15-along-to-the-next-day");
    app.press(&[keysym::ESCAPE]);
    let is_today = |event: &Value| {
        let start = event["start"]["dateTime"].as_str().unwrap();
        start.starts_with(&today())
    };
    at_the_server(&desk, "c-main", "Site visit", is_today);

    // Its own day is there again and it is the chosen one, so the same key takes it to the same place. Put down there, it is another day's.
    sees(&spoken("today", " %Y"));
    app.press(&[CONTROL, SHIFT, keysym::RIGHT]);
    eyes.hears(&there);
    app.press(&[keysym::RETURN]);
    sees("Moved “Site visit” to");
    at_the_server(&desk, "c-main", "Site visit", |event| !is_today(event));

    // Escape in the panel, and Undo.
    app.press(&[CONTROL, key(b'n')]);
    app.focus("quickTitle");
    types(&app, "Lunch with Sam 12:00-13:00");
    app.press(&[keysym::ESCAPE]);
    app.focus("calendarHours");
    sees("Discarded “Lunch with Sam”");
    desk.picture("16-discarded");
    app.press(&[CONTROL, key(b'z')]);
    app.focus("quickTitle");
    sees("The time was read from what you typed. The title will be “Lunch with Sam”.");
    app.press(&[keysym::RETURN]);
    sees("Saved “Lunch with Sam” for");
    at_the_server(&desk, "c-main", "Lunch with Sam", |event| {
        starts(event, "00")
    });
    end(app);
}

/// Somebody deleted the event a moment before it is named anew here: the server doesn't take the change, and that is said.
#[test]
fn what_the_server_does_not_take_is_said() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let id = {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        book.put("c-main", &event("Site visit", "09:00", "10:00"))
    };
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = begin(&desk, 1);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));
    choose(&mut app);
    app.press(&[F2]);
    app.focus("renameInput");
    desk.graph.mailbox().calendar().remove_elsewhere(&id);
    app.press(&[CONTROL, key(b'a')]);
    types(&app, "Late visit");
    app.press(&[keysym::RETURN]);
    sees("Saved “Late visit”");
    sees("Couldn't save “Late visit”.");
    desk.picture("20-not-saved");
    assert_eq!(subjects(&desk, "c-main"), [""; 0]);
    app.quit();
}

/// One pane at a time: the same keys, and every panel fits.
#[test]
fn an_event_is_made_and_deleted_in_a_narrow_window() {
    let Some(mut desk) = Desk::with_screen((500, 700)) else {
        return;
    };
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let _book = desk.graph.mailbox().calendar();
    let mut app = begin(&desk, 0);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));
    app.press(&[CONTROL, key(b'n')]);
    app.focus("quickTitle");
    types(&app, "Lunch with Sam 12:00-13:00");
    sees("The time was read from what you typed. The title will be “Lunch with Sam”.");
    desk.picture("30-narrow-new-event");
    app.press(&[keysym::RETURN]);
    app.focus("calendarHours");
    sees("Saved “Lunch with Sam” for");
    choose(&mut app);
    app.press(&[keysym::RETURN]);
    app.focus("tool-edit");
    sees("Today, 12:00–13:00");
    desk.picture("31-narrow-looking");
    app.press(&[keysym::DELETE]);
    sees("Deleted “Lunch with Sam”");
    desk.picture("32-narrow-deleted");
    desk.wait_until("nothing is left", |desk| {
        subjects(desk, "c-main").is_empty()
    });
    end(app);
}

/// The window of a form has the keyboard.
fn to_the_form(app: &mut App, field: &str) {
    app.expect("windows of events shown windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.focus(field);
}

/// The window of the form is gone, and the calendar has the keyboard.
fn back_from_the_form(app: &mut App) {
    app.expect("windows of events shown windows=0");
    app.keys.as_mut().unwrap().go_back();
}

/// Goes on with these keys until `item` has the keyboard.
fn go_to(app: &mut App, keys: &[u32], item: &str) {
    app.drain();
    for _ in 0..40 {
        app.press(keys);
        let moved = app.expect("focus moved item=");
        if moved.contains(&format!("item={item} ")) {
            return;
        }
    }
    panic!("the keys never reach {item}");
}

/// The form of a new meeting: who, what, as whole days, and sent; then closed with something in it, which is kept.
#[test]
fn a_meeting_is_written_in_the_form_and_sent() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let _book = desk.graph.mailbox().calendar();
    let mut app = begin(&desk, 0);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));

    app.press(&[CONTROL, SHIFT, key(b'q')]);
    to_the_form(&mut app, "peopleInput");
    app.type_text("sam");
    app.press(&[SHIFT, key(b'2')]);
    app.type_text("example.com");
    app.press(&[keysym::RETURN]);
    app.press(&[SHIFT, keysym::TAB]);
    app.focus("formTitle");
    types(&app, "Offsite");
    sees("Kept on this computer until you send it");
    go_to(&mut app, &[keysym::TAB], "formAllDay");
    app.press(&[keysym::SPACE]);
    desk.picture("40-form");
    app.press(&[CONTROL, keysym::RETURN]);
    back_from_the_form(&mut app);
    sees("Sending “Offsite” to 1 person");
    desk.picture("41-sending");
    at_the_server(&desk, "c-main", "Offsite", |event| {
        event["isAllDay"] == json!(true)
            && event["attendees"][0]["emailAddress"]["address"] == "sam@example.com"
    });
    desk.wait_until("Sam hears of it", |desk| {
        let mut mailbox = desk.graph.mailbox();
        mailbox.calendar().mailed("invitation") == ["sam@example.com"]
    });

    // Closing asks nothing and loses nothing.
    app.press(&[CONTROL, SHIFT, key(b'q')]);
    to_the_form(&mut app, "peopleInput");
    app.press(&[SHIFT, keysym::TAB]);
    app.focus("formTitle");
    types(&app, "Budget");
    app.press(&[CONTROL, key(b'w')]);
    back_from_the_form(&mut app);
    sees("Not sent yet. Kept as a draft.");
    desk.picture("42-kept");
    assert_eq!(subjects(&desk, "c-main"), ["Offsite"]);
    end(app);
}

/// Somebody else changes the event while it is being changed here: it is said, what was typed stays, and both are saved. Undo opens the
/// form again.
#[test]
fn an_event_is_changed_in_the_form_while_somebody_else_changes_it() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let id = {
        let mut mailbox = desk.graph.mailbox();
        let mut visit = event("Site visit", "09:00", "10:00");
        visit["location"] = json!({"displayName": "Room 1"});
        mailbox.calendar().put("c-main", &visit)
    };
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = begin(&desk, 1);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));
    choose(&mut app);
    app.press(&[keysym::RETURN]);
    app.focus_and_rest("tool-edit");
    app.press(&[keysym::RETURN]);
    to_the_form(&mut app, "formTitle");
    sees("Edit “Site visit”");
    app.press(&[CONTROL, key(b'a')]);
    types(&app, "Late visit");

    let changes = json!({"location": {"displayName": "Room 2"}});
    desk.graph
        .mailbox()
        .calendar()
        .change_elsewhere(&id, &changes);
    app.keys.as_mut().unwrap().switch_to(0);
    app.press(&[keysym::F9]);
    sees("it is in Room 2 now.");
    app.keys.as_mut().unwrap().switch_to(0);
    desk.picture("50-changed-elsewhere");
    // It isn't sent over that, and nothing of it is lost.
    app.press(&[CONTROL, keysym::RETURN]);
    go_to(&mut app, &[SHIFT, keysym::TAB], "action-take-over");
    app.press(&[keysym::RETURN]);
    desk.wait_until("it is taken over", |desk| {
        !eyes.sees(desk, "it is in Room 2 now.")
    });
    assert_eq!(subjects(&desk, "c-main"), ["Site visit"]);
    app.press(&[CONTROL, keysym::RETURN]);
    back_from_the_form(&mut app);
    sees("Saved “Late visit”");
    app.press(&[CONTROL, key(b'z')]);
    to_the_form(&mut app, "formTitle");
    sees("Edit “Late visit”");
    desk.picture("51-taken-back");
    assert_eq!(subjects(&desk, "c-main"), ["Site visit"]);
    app.press(&[CONTROL, keysym::RETURN]);
    back_from_the_form(&mut app);
    at_the_server(&desk, "c-main", "Late visit", |event| {
        event["location"]["displayName"] == "Room 2"
    });
    end(app);
}

/// In the smallest window everything of the form is there, and what is thrown away can be brought back.
#[test]
fn the_form_in_a_narrow_window() {
    let Some(mut desk) = Desk::with_screen((500, 700)) else {
        return;
    };
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let _book = desk.graph.mailbox().calendar();
    let mut app = begin(&desk, 0);
    let sees = |words: &str| desk.wait_until(words, |desk| eyes.sees(desk, words));
    app.press(&[CONTROL, SHIFT, key(b'q')]);
    to_the_form(&mut app, "peopleInput");
    app.press(&[SHIFT, keysym::TAB]);
    app.focus("formTitle");
    types(&app, "Lunch");
    desk.picture("60-narrow-form");
    go_to(&mut app, &[keysym::TAB], "formReminder");
    desk.picture("61-narrow-form-below");
    app.press(&[CONTROL, SHIFT, key(b'd')]);
    back_from_the_form(&mut app);
    sees("Discarded “Lunch”");
    app.press(&[CONTROL, key(b'z')]);
    to_the_form(&mut app, "formTitle");
    app.press(&[CONTROL, keysym::RETURN]);
    back_from_the_form(&mut app);
    sees("Saved “Lunch” for");
    at_the_server(&desk, "c-main", "Lunch", |event| {
        event["attendees"]
            .as_array()
            .is_none_or(std::vec::Vec::is_empty)
    });
    end(app);
}
