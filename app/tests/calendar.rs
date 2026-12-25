//! One's own calendars end to end, on a desk of its own ([`desk`]) with the fake Microsoft Graph: what the server has is read, kept
//! and drawn; what is changed there comes, also while my-mail is offline or starts again. Nothing here reaches the screen of whoever
//! runs the tests.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::pointer::Eyes;
use desk::{App, Desk, first_sign_in, keysym};
use serde_json::{Value, json};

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
    // Nothing can be made or changed here yet: a letter does not begin an event.
    app.type_text("a");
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
