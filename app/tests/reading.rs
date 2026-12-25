//! The reading pane end to end, on a desk of its own ([`desk`]) with a mailbox on the fake Microsoft
//! Graph, with the keyboard only: every kind of message, its files, links and invitation, a
//! conversation, no connection, an account that goes while its message loads, and a hundred messages passed
//! over quickly.
//!
//! What the pane shows is read in the debug log (`message shown state=… body=…`): states, never words.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stdout
)]

mod desk;
mod pictures;

use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk::{App, Desk, Visit, fake, first_sign_in, keysym, open_accounts};
use fake::Message;
use my_mail_core::Day;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

/// The rows of the Inbox, the newest first; under them are [`OLDER`] plain messages.
const TALK: usize = 0;
const PLAIN: usize = 1;
const HTML: usize = 2;
const SHOP: usize = 3;
const FILES: usize = 4;
const MEETING: usize = 5;
const OLDER: u32 = 120;
/// How many of those are years old, at the end of the list.
const OLD: u32 = 3;
const ROWS: usize = 6 + OLDER as usize;

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0,
    8, 0, 0, 0, 8, 8, 6, 0, 0, 0, 0, 0, 0, 0,
];

fn body(message: &mut Message, kind: &str, content: &str) {
    message.properties.insert(
        "body".to_owned(),
        json!({"contentType": kind, "content": content}),
    );
}

fn file(id: &str, name: &str, size: usize, content_id: Option<&str>) -> Value {
    json!({
        "@odata.type": "#microsoft.graph.fileAttachment", "id": id, "name": name,
        "contentType": "application/octet-stream", "size": size,
        "isInline": content_id.is_some(), "contentId": content_id,
    })
}

/// The day of the meeting, and those after it: near enough for the calendar to go there.
fn meeting_day(later: i64) -> String {
    let today = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let today = i64::try_from(today.as_secs() / 86_400).unwrap();
    let (year, month, day) = Day::from_epoch_days(today + 30 + later).unwrap().date();
    format!("{year}-{month:02}-{day:02}")
}

fn event() -> Value {
    let day = meeting_day(0);
    json!({
        "id": "e", "subject": "Q1 planning", "isAllDay": false, "isCancelled": false,
        "isOrganizer": false, "responseRequested": true, "allowNewTimeProposals": true,
        "seriesMasterId": null, "showAs": "tentative", "type": "singleInstance",
        "responseStatus": {"response": "notResponded", "time": "0001-01-01T00:00:00Z"},
        "start": {"dateTime": format!("{day}T13:00:00.0000000"), "timeZone": "UTC"},
        "end": {"dateTime": format!("{day}T14:00:00.0000000"), "timeZone": "UTC"},
        "location": {"displayName": "Room 4"},
        "organizer": {"emailAddress": {"name": "Priya", "address": "priya@example.com"}},
    })
}

fn json_answer(value: &Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(value)
}

fn bytes(content: &[u8]) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(content.to_vec(), "application/octet-stream")
}

/// Everything is read already, so that nothing is marked while a test looks.
fn fill(desk: &Desk) {
    let mut mailbox = desk.graph.mailbox();
    mailbox.fill("f-inbox", OLDER);
    let newest = 1_000_000;
    for (id, back) in [
        ("talk-3", 0),
        ("plain", 1),
        ("html", 2),
        ("shop", 3),
        ("files", 4),
        ("meeting", 5),
        ("talk-2", 6),
        ("talk-1", 7),
    ] {
        mailbox.add_message(id, "f-inbox", newest - back);
    }
    for (id, message) in &mut mailbox.messages {
        message.read = true;
        if id.starts_with("talk") {
            "c-talk".clone_into(&mut message.conversation);
        }
    }
    let mut change = |id: &str, call: &dyn Fn(&mut Message)| {
        call(mailbox.messages.get_mut(id).unwrap());
    };
    change("plain", &|message| {
        body(
            message,
            "text",
            "Read https://example.com/plan first.\n> Is it done?\n\nYes.",
        );
    });
    change("html", &|message| {
        let html = "<p style=\"color: #333\">Hello</p><img src=\"cid:logo@example.com\">";
        body(message, "html", html);
    });
    change("shop", &|message| {
        let address = format!("https://{}/sale.png", pictures::HOST);
        let html = format!("<p>Winter sale</p><img src=\"{address}\" width=\"80\">");
        let html = html.as_str();
        body(message, "html", html);
    });
    change("files", &|message| {
        message
            .properties
            .insert("hasAttachments".to_owned(), json!(true));
    });
    change("meeting", &|message| {
        for (name, value) in [
            ("@odata.type", json!("#microsoft.graph.eventMessageRequest")),
            ("meetingMessageType", json!("meetingRequest")),
            ("event", event()),
        ] {
            message.properties.insert(name.to_owned(), value);
        }
    });
    // Older than what is kept for reading without a connection: only what was opened is here.
    for id in 1..=OLD {
        change(&format!("f-inbox-{id:04}"), &|message| {
            let old = format!("2020-01-0{id}T08:00:00Z");
            message
                .properties
                .insert("receivedDateTime".to_owned(), json!(old));
        });
    }
    let logo = json!({"value": [file("logo", "logo.png", PNG.len(), Some("logo@example.com"))]});
    mailbox.serve("GET /messages/html/attachments", json_answer(&logo));
    mailbox.serve("GET /messages/html/attachments/logo/$value", bytes(PNG));
    let files = json!({"value": [
        file("plan", "plan.txt", 8, None), file("run", "install.sh", 10, None),
    ]});
    mailbox.serve("GET /messages/files/attachments", json_answer(&files));
    mailbox.serve(
        "GET /messages/files/attachments/plan/$value",
        bytes(b"The plan"),
    );
    mailbox.serve(
        "GET /messages/files/attachments/run/$value",
        bytes(b"#!/bin/sh\n"),
    );
    mailbox.serve("GET /events/e", json_answer(&event()));
    mailbox.serve("GET /calendarView", json_answer(&json!({"value": []})));
    mailbox.serve("POST /events/e/accept", ResponseTemplate::new(202));
    mailbox.serve(
        "POST /events/e/tentativelyAccept",
        ResponseTemplate::new(202),
    );
}

/// The app with the whole Inbox in its list.
fn start(desk: &Desk) -> App {
    fill(desk);
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    // It is synced by then; that may be said before or after.
    app.expect(&format!("list shown state=\"rows\" rows={ROWS}"));
    app
}

/// Selects `row` from the top of the list and waits until its body is in this state.
fn read(app: &mut App, row: usize, body: &str) -> String {
    app.press(&[keysym::HOME]);
    let mut opening = app.expect("message opening pane=");
    for _ in 0..row {
        app.press(&[keysym::DOWN]);
        opening = app.expect("message opening pane=");
    }
    shows_pane(app, &opening, body)
}

/// Waits for the showing that the row selected last asks for. What was shown before stays until then,
/// and its own body may still come.
fn opens(app: &mut App, body: &str) -> String {
    let opening = app.expect("message opening pane=");
    shows_pane(app, &opening, body)
}

fn shows_pane(app: &mut App, opening: &str, body: &str) -> String {
    let pane = opening.rsplit("pane=").next().unwrap().trim();
    app.expect_all(&[
        "message shown",
        &format!("pane={pane} "),
        &format!("body=\"{body}\""),
    ])
}

fn shows(app: &mut App, body: &str) -> String {
    app.expect_all(&["message shown", &format!("body=\"{body}\"")])
}

/// The network goes: the portal says so, and every answer breaks off, as it does without one.
fn cut(desk: &Desk) {
    let broken = ResponseTemplate::new(200)
        .insert_header("content-length", "100000")
        .set_body_string("{");
    desk.graph.mailbox().fail("/", u32::MAX, broken);
    desk.network(false);
}

/// From the list into the message, then on with Tab to `items` in this order.
fn tab_to(app: &mut App, items: &[&str]) {
    app.press(&[keysym::RETURN]);
    app.focus("readingScroller");
    tab_on(app, items);
}

fn tab_on(app: &mut App, items: &[&str]) {
    for item in items {
        app.press(&[keysym::TAB]);
        app.focus(item);
    }
}

fn back_to_the_list(app: &mut App) {
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
}

#[test]
fn text_pictures_links_and_a_conversation() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let shop = pictures::Pictures::start(&desk.runtime, &desk.folder);
    desk.pictures = Some(shop.setting.clone());
    let mut app = start(&desk);

    // Plain text: its link is a Tab stop and opens in the browser.
    let shown = read(&mut app, PLAIN, "text");
    assert!(shown.contains("state=\"conversation\"") || shown.contains("state=\"message\""));
    desk.visits.lock().unwrap().push(Visit::Stay);
    tab_to(&mut app, &["senderRow", "senderDetailsArrow", "textLink"]);
    app.press(&[keysym::RETURN]);
    desk.wait_until("the link is opened", |desk| {
        desk.opened()
            .last()
            .is_some_and(|(_, url)| url == "https://example.com/plan")
    });
    back_to_the_list(&mut app);

    // HTML with a picture of its own message: nothing to be asked about.
    let shown = read(&mut app, HTML, "html");
    assert!(shown.contains("pictures_blocked=false"), "{shown}");
    desk.wait_for_count("the picture was fetched", 1, |desk| {
        desk.graph.mailbox().asked("/attachments/logo/")
    });

    // HTML with a picture from elsewhere: blocked, then let in this once, and again blocked the next time.
    let shown = read(&mut app, SHOP, "html");
    assert!(shown.contains("pictures_blocked=true"), "{shown}");
    assert_eq!(shop.requests(), Vec::<String>::new(), "nobody was asked");
    tab_to(
        &mut app,
        &["senderRow", "senderDetailsArrow", "picturesOnce"],
    );
    app.press(&[keysym::SPACE]);
    app.expect("pictures_blocked=false");
    desk.wait_until("the picture was fetched", |_| {
        shop.requests() == ["GET /sale.png HTTP/1.1"]
    });
    back_to_the_list(&mut app);
    read(&mut app, HTML, "html");
    let shown = read(&mut app, SHOP, "html");
    assert!(shown.contains("pictures_blocked=true"), "{shown}");
    assert_eq!(shop.requests().len(), 1, "blocked again");

    // Always from this sender: no more bar, for any message of theirs.
    tab_to(
        &mut app,
        &[
            "senderRow",
            "senderDetailsArrow",
            "picturesOnce",
            "picturesAlways",
        ],
    );
    app.press(&[keysym::SPACE]);
    app.expect("pictures_blocked=false");
    back_to_the_list(&mut app);
    read(&mut app, HTML, "html");
    let shown = read(&mut app, SHOP, "html");
    assert!(shown.contains("pictures_blocked=false"), "{shown}");

    // The conversation: the newest open, an older one opens with Enter.
    let shown = read(&mut app, TALK, "text");
    assert!(
        shown.contains("state=\"conversation\"") && shown.contains("messages=3 open=1"),
        "{shown}"
    );
    tab_to(
        &mut app,
        &["senderRow", "senderDetailsArrow", "foldedMessage"],
    );
    app.press(&[keysym::RETURN]);
    app.expect("messages=3 open=2");
    app.quit();
}

#[test]
fn files_are_opened_and_saved_and_an_invitation_answered() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    read(&mut app, FILES, "text");
    app.expect("files=\"ready,program\"");
    tab_to(
        &mut app,
        &["senderRow", "senderDetailsArrow", "attachmentCard"],
    );
    app.press(&[keysym::RETURN]);
    desk.wait_until("the file is given to the portal", |desk| {
        *desk.files.lock().unwrap() == [b"The plan"]
    });

    // Saved where the user chooses; first nothing is chosen, then a folder that is not there.
    let saved = desk.folder.join("home/My plan.txt");
    let nowhere = desk.folder.join("home/gone/plan.txt");
    desk.choices.lock().unwrap().push(nowhere);
    tab_on(&mut app, &["attachmentAction"]);
    app.press(&[keysym::SPACE]);
    app.expect("files=\"failed,program\"");
    desk.choices.lock().unwrap().push(saved.clone());
    // Trying again saves to the same place, where the folder is now.
    std::fs::create_dir(desk.folder.join("home/gone")).unwrap();
    app.press(&[keysym::SPACE]);
    app.expect("files=\"ready,program\"");
    assert_eq!(
        std::fs::read(desk.folder.join("home/gone/plan.txt")).unwrap(),
        b"The plan"
    );
    app.press(&[keysym::SPACE]);
    desk.wait_until("the file is saved", |_| {
        std::fs::read(&saved).is_ok_and(|content| content == b"The plan")
    });
    // Nothing is chosen: nothing happens.
    let choosers = || desk.choosers.load(Ordering::SeqCst);
    let before = choosers();
    app.press(&[keysym::SPACE]);
    // The program can only be saved.
    let program = desk.folder.join("home/install.sh");
    desk.wait_until("the chooser was closed", |_| choosers() > before);
    desk.choices.lock().unwrap().push(program.clone());
    tab_on(&mut app, &["attachmentAction"]);
    app.press(&[keysym::SPACE]);
    desk.wait_until("the program is saved", |_| program.exists());
    assert_eq!(desk.files.lock().unwrap().len(), 1, "and was not opened");
    back_to_the_list(&mut app);

    // The invitation: accepted, taken back, and accepted for good.
    read(&mut app, MEETING, "text");
    tab_to(
        &mut app,
        &["senderRow", "senderDetailsArrow", "acceptButton"],
    );
    app.press(&[keysym::SPACE]);
    app.expect("answer=\"accepted\"");
    app.expect("toast shown");
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("answer=\"\"");
    assert_eq!(desk.graph.mailbox().asked("/events/e/accept"), 0);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    tab_to(
        &mut app,
        &["senderRow", "senderDetailsArrow", "acceptButton"],
    );
    app.press(&[keysym::SPACE]);
    app.expect("answer=\"accepted\"");
    // Quitting sends it.
    app.quit();
    assert_eq!(desk.graph.mailbox().asked("/events/e/accept"), 1);
}

#[test]
fn another_time_is_proposed_with_the_keyboard() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    read(&mut app, MEETING, "text");
    let to_the_button = [
        "senderRow",
        "senderDetailsArrow",
        "acceptButton",
        "maybeButton",
        "declineButton",
        "proposeButton",
    ];
    tab_to(&mut app, &to_the_button);
    app.press(&[keysym::SPACE]);
    app.focus("dayGrid");
    // Left without proposing, nothing is answered and the button has the keyboard again.
    app.press(&[keysym::ESCAPE]);
    app.focus("proposeButton");
    app.press(&[keysym::SPACE]);
    app.focus("dayGrid");

    // The next day at the same time, with a note.
    app.press(&[keysym::RIGHT]);
    tab_on(
        &mut app,
        &["usualTimes", "timeField", "proposalAnswer", "fieldInput"],
    );
    app.type_text("later");
    tab_on(&mut app, &["proposalConfirm"]);
    app.press(&[keysym::SPACE]);
    app.expect("answer=\"tentative\"");
    app.focus("changeAnswer");
    app.expect("toast shown");
    let sent = "/events/e/tentativelyAccept";
    assert_eq!(desk.graph.mailbox().asked(sent), 0, "it can be taken back");
    // Quitting sends it.
    app.quit();
    let requests = desk
        .runtime
        .block_on(desk.graph.server().received_requests())
        .unwrap();
    let bodies: Vec<Value> = requests
        .iter()
        .filter(|request| request.url.path().ends_with(sent))
        .map(|request| request.body_json().unwrap())
        .collect();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0]["sendResponse"], json!(true));
    assert_eq!(bodies[0]["comment"], json!("later"));
    let proposed = &bodies[0]["proposedNewTime"];
    let day = meeting_day(1);
    for (side, time) in [("start", "13:00:00"), ("end", "14:00:00")] {
        let said = proposed[side]["dateTime"].as_str().unwrap();
        assert!(said.starts_with(&format!("{day}T{time}")), "{proposed}");
        assert_eq!(proposed[side]["timeZone"], json!("UTC"));
    }
}

#[test]
fn without_a_connection_and_without_the_account() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    read(&mut app, PLAIN, "text");

    // What was read is there; what was not says so, and comes with the connection.
    cut(&desk);
    app.expect("sync state shown state=\"offline\"");
    read(&mut app, HTML, "html");
    app.press(&[keysym::END]);
    app.expect(&format!("message selected row={}", ROWS - 1));
    opens(&mut app, "offline");
    desk.graph.mailbox().heal();
    desk.network(true);
    shows(&mut app, "text");

    // The server fails: said, and trying again helps.
    desk.graph.mailbox().fail(
        "/messages/f-inbox-0002",
        20,
        fake::error(400, "ErrorInvalidRequest"),
    );
    app.press(&[keysym::UP]);
    app.expect(&format!("message selected row={}", ROWS - 2));
    opens(&mut app, "error");
    desk.graph.mailbox().heal();
    tab_to(&mut app, &["senderRow", "senderDetailsArrow", "bodyRetry"]);
    app.press(&[keysym::SPACE]);
    shows(&mut app, "text");
    back_to_the_list(&mut app);

    // The account is removed while its message loads: nothing of it stays, and nothing comes.
    desk.graph.mailbox().delay = Duration::from_secs(4);
    app.press(&[keysym::UP]);
    app.expect(&format!("message selected row={}", ROWS - 3));
    opens(&mut app, "loading");
    open_accounts(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect_all(&["message shown", "state=\"none\"", "messages=0"]);
    std::thread::sleep(Duration::from_secs(5));
    let late = app.drain();
    assert!(
        !late.iter().any(|line| line.contains("message shown")),
        "{late:#?}"
    );
    app.quit();
}

#[test]
fn a_hundred_messages_are_passed_over_quickly() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    read(&mut app, MEETING, "text");
    app.drain();
    desk.graph.mailbox().requests.clear();
    for _ in 0..100 {
        app.press(&[keysym::DOWN]);
    }
    for _ in 0..100 {
        app.press(&[keysym::UP]);
    }
    for _ in 0..90 {
        app.press(&[keysym::DOWN]);
    }
    let last = MEETING + 90;
    app.expect(&format!("message selected row={last}"));
    // Its own body, however many were on their way; and the list was not held up by them.
    let id = format!("/messages/f-inbox-{:04}?", 120 - 90);
    desk.wait_until("the last one is asked for", |desk| {
        desk.graph.mailbox().asked(&id) > 0
    });
    // Whatever still comes for the rows passed over changes nothing.
    std::thread::sleep(Duration::from_secs(1));
    app.drain();
    app.expect_state("message shown", "body=\"text\"");
    let asked = desk.graph.mailbox().asked("/messages/f-inbox-");
    println!("290 rows passed over: {asked} requests for bodies");
    app.quit();
}

/// A picture of 64 million pixels, by what its beginning says: two fill a message, and two such messages
/// the room of a conversation.
fn large_picture() -> Vec<u8> {
    let mut picture = PNG[..16].to_vec();
    picture.extend([8000_u32.to_be_bytes(), 8000_u32.to_be_bytes()].concat());
    picture.extend(&PNG[24..]);
    picture
}

/// What has no room is said, and shown when another message can make way.
#[test]
fn too_many_pictures_are_said_and_make_way_for_each_other() {
    use base64::Engine as _;
    let Some(desk) = Desk::new() else {
        return;
    };
    let picture = base64::engine::general_purpose::STANDARD.encode(large_picture());
    let picture =
        format!("<img src=\"data:image/png;base64,{picture}\" width=\"20\" height=\"20\">");
    {
        let mut mailbox = desk.graph.mailbox();
        for (id, order, pictures) in [
            ("talk-1", 1, 2),
            ("talk-2", 2, 2),
            ("talk-3", 3, 2),
            ("alone", 0, 3),
        ] {
            mailbox.add_message(id, "f-inbox", 1_000 + order);
            let message = mailbox.messages.get_mut(id).unwrap();
            // The unread ones of a conversation are open.
            message.read = id == "alone";
            if id != "alone" {
                "c-talk".clone_into(&mut message.conversation);
            }
            let text = format!("<p>Hello</p>{}", picture.repeat(pictures));
            body(message, "html", &text);
        }
    }
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::HOME]);
    // Two have the room, and the one that came last says so: the third, or another one on a busy computer.
    let missing = |line: &str| -> Vec<String> {
        let (_, from) = line.split_once("pictures_missing=\"").unwrap();
        let (each, _) = from.split_once('"').unwrap();
        each.split(',').map(str::to_owned).collect()
    };
    let shown = missing(&app.expect_all(&["message shown", "askable"]));
    assert_eq!(shown.len(), 3, "{shown:?}");
    let last = shown.iter().position(|one| one == "askable").unwrap();
    // Each page is a stop of its own, which has no name.
    let mut stops = ["senderRow", "senderDetailsArrow", ""].repeat(last);
    stops.extend(["senderRow", "senderDetailsArrow", "picturesOnce"]);
    tab_to(&mut app, &stops);
    app.press(&[keysym::SPACE]);
    // It has it now, and one that made way says so.
    let shown = loop {
        let shown = missing(&app.expect_all(&["message shown", "askable"]));
        if shown[last].is_empty() {
            break shown;
        }
    };
    let without = shown.iter().filter(|one| *one == "askable").count();
    assert_eq!(without, 1, "{shown:?}");
    back_to_the_list(&mut app);
    // Alone it has too many itself.
    app.press(&[keysym::DOWN]);
    app.expect("pictures_missing=\"full\"");
}

/// A megabyte without a space, as text: laid out by the window itself it would not answer for a quarter of a
/// minute.
#[test]
fn an_endless_word_does_not_stop_the_window() {
    let Some(desk) = Desk::new() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.add_message("other", "f-inbox", 1_000);
        mailbox.add_message("word", "f-inbox", 999);
        let message = mailbox.messages.get_mut("word").unwrap();
        body(message, "text", &"x".repeat(1_000_000));
    }
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::HOME]);
    app.expect("message shown");
    app.press(&[keysym::DOWN]);
    app.expect_all(&["message shown", "body=\"html\""]);
    let started = std::time::Instant::now();
    app.press(&[keysym::RETURN]);
    app.focus("readingScroller");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    let took = started.elapsed();
    assert!(took < Duration::from_secs(5), "it took {took:?}");
    // Without a screen reader nothing is read for one.
    let is_collected = |line: &String| line.contains("collected for a screen reader");
    assert!(!app.seen.iter().any(is_collected));
}
