//! Writing and sending, end to end, on a desk of its own ([`desk`]) with a mailbox on the fake
//! Microsoft Graph and the keyboard only. What it is about: nothing that was written is lost, and
//! nothing is sent twice, also when the sending is undone or my-mail quits meanwhile.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "writing/aloud.rs"]
mod aloud;
mod desk;
#[path = "writing/elsewhere.rs"]
mod elsewhere;
#[path = "writing/files.rs"]
mod files;
#[path = "writing/here.rs"]
mod here;
#[path = "writing/outbox.rs"]
mod outbox;
#[path = "writing/pane.rs"]
mod pane;
#[path = "writing/pointer.rs"]
mod pointer;
#[path = "writing/recipients.rs"]
mod recipients;
#[path = "writing/recovered.rs"]
mod recovered;
#[path = "writing/signatures.rs"]
mod signatures;
#[path = "writing/waiting.rs"]
mod waiting;
#[path = "writing/windows.rs"]
mod windows;

use std::time::Duration;

use desk::{App, Desk, first_sign_in, keysym};

const F6: u32 = keysym::F6;
/// The undo time as it is at first.
const UNDO_TIME: Duration = Duration::from_secs(10);

const fn key(letter: u8) -> u32 {
    letter as u32
}

fn start() -> Option<(Desk, App)> {
    let desk = Desk::new()?;
    let app = begin(&desk);
    Some((desk, app))
}

/// The same with somebody who listens to what a screen reader gets; none where AT-SPI is not installed.
fn start_aloud() -> Option<(Desk, desk::pointer::Eyes, App)> {
    let mut desk = Desk::new()?;
    let Some(eyes) = desk::pointer::Eyes::open(&mut desk) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must have at-spi2-core for this test"
        );
        eprintln!("skipped: at-spi2-core is not installed");
        return None;
    };
    let app = begin(&desk);
    Some((desk, eyes, app))
}

/// my-mail with an account and three messages, the newest of them read.
fn begin(desk: &Desk) -> App {
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.fill("f-inbox", 3);
        for message in mailbox.messages.values_mut() {
            message.received *= 3_600;
        }
    }
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    app.expect("list shown state=\"rows\" rows=3 ");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app
}

fn go_to_new_window(app: &mut App) {
    app.keys.as_mut().unwrap().go_to_new_window();
}

fn go_back(app: &mut App) {
    app.keys.as_mut().unwrap().go_back();
}

/// Ctrl+N, and a mail to somebody with this subject and text; the keyboard is in its window.
fn write(app: &mut App, subject: &str, text: &str) {
    app.press(&[keysym::CONTROL, key(b'n')]);
    app.expect("writing windows shown");
    go_to_new_window(app);
    app.focus("toInput");
    app.type_text("sam");
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.com");
    app.press(&[keysym::RETURN]);
    // To the subject the way the eye goes: past Cc and Bcc.
    tab_to(app, "subjectInput");
    app.type_text(subject);
    app.press(&[keysym::TAB]);
    app.focus("bodyArea");
    app.type_text(text);
}

/// Ctrl+, and the section Writing, with the keyboard on the sections.
fn open_writing_settings(app: &mut App) {
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..5 {
        app.press(&[keysym::DOWN]);
    }
    app.expect("settings section shown section=\"Writing\"");
}

/// Tab until the keyboard is on `item`.
fn tab_to(app: &mut App, item: &str) {
    let mut places = Vec::new();
    for _ in 0..40 {
        let place = tab(app);
        if place.contains(&format!("item={item} ")) {
            return;
        }
        places.push(place);
    }
    panic!("Tab never comes to {item}, only to {places:#?}");
}

/// Lets what was just done move the focus, so that the next line about it is about the next key.
fn settle(app: &mut App) {
    std::thread::sleep(Duration::from_millis(200));
    app.drain();
}

/// Where Tab goes.
fn tab(app: &mut App) -> String {
    settle(app);
    app.press(&[keysym::TAB]);
    app.expect("focus moved item=")
}

/// Where Shift+Tab goes.
fn back_tab(app: &mut App) -> String {
    settle(app);
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.expect("focus moved item=")
}

/// Where F6 goes.
fn next_pane(app: &mut App) -> String {
    settle(app);
    app.press(&[F6]);
    app.expect("focus moved item=")
}

/// Opens the only draft from the Drafts folder, with Enter; the keyboard is in its window.
fn open_draft(app: &mut App) {
    app.press(&[keysym::CONTROL, key(b'y')]);
    app.focus("folderField");
    app.type_text("drafts");
    app.press(&[keysym::RETURN]);
    // What was just written is there at once.
    app.expect_each(&[
        "list shown state=\"rows\" rows=1 ",
        "focus moved item=messageList ",
    ]);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(app);
}

/// The subjects and texts of a folder on the server.
fn server(desk: &Desk, folder: &str) -> Vec<(String, String)> {
    desk.graph.mailbox().written(folder)
}

/// Waits until this folder on the server holds one mail, with this subject and this text.
fn holds(desk: &Desk, folder: &str, subject: &str, text: &str) {
    desk.wait_until(&format!("{subject} is in {folder}"), |desk| {
        matches!(&server(desk, folder)[..], [(own, html)] if own == subject && html.contains(text))
    });
}

fn sends(desk: &Desk) -> usize {
    desk.graph.mailbox().wrote("/send")
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

#[test]
fn a_mail_is_written_saved_closed_opened_again_and_sent_once() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    app.expect("draft state shown state=\"saved\"");
    holds(&desk, "f-drafts", "plan", "hello");

    // Closing asks nothing, and keeps what was typed a moment before it.
    app.type_text("again");
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect_each(&["writing windows shown windows=0", "toast shown"]);
    holds(&desk, "f-drafts", "plan", "helloagain");
    go_back(&mut app);

    open_draft(&mut app);
    app.focus("bodyArea");
    app.type_text("third");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    assert_eq!(sends(&desk), 0, "it can still be taken back");
    app.expect("toast shown");
    app.expect("kind=\"success\"");
    let sent = server(&desk, "f-sent");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.contains("helloagain") && sent[0].1.contains("third"));
    assert_eq!(server(&desk, "f-drafts"), []);
    // Sent Items has it without waiting for the next round.
    app.press(&[keysym::CONTROL, key(b'y')]);
    app.focus("folderField");
    app.type_text("sent");
    app.press(&[keysym::RETURN]);
    let asked = std::time::Instant::now();
    app.expect("list shown state=\"rows\" rows=1 ");
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert_eq!(sends(&desk), 1);
    end(app);
}

#[test]
fn a_send_is_undone_and_nothing_goes_out() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    app.expect("toast shown");
    go_back(&mut app);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    app.focus("bodyArea");
    app.type_text("more");
    std::thread::sleep(UNDO_TIME + Duration::from_secs(2));
    assert_eq!(sends(&desk), 0);
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("writing windows shown windows=0");
    desk.wait_until("the draft has both texts", |desk| {
        let drafts = server(desk, "f-drafts");
        drafts.len() == 1 && drafts[0].1.contains("hello") && drafts[0].1.contains("more")
    });
    assert_eq!(sends(&desk), 0);
    assert_eq!(server(&desk, "f-sent"), []);
    end(app);
}

/// Settings → Writing → Undo send, Off: the mail goes at once, and nothing offers to take it back.
#[test]
fn without_an_undo_time_a_mail_goes_at_once() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    open_writing_settings(&mut app);
    tab_to(&mut app, "undoTimes");
    app.press(&[keysym::HOME]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    write(&mut app, "plan", "hello");
    let before = app.seen.len();
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect_each(&["writing windows shown windows=0", "kind=\"success\""]);
    go_back(&mut app);
    let mut since = app.seen[before..].iter();
    assert!(!since.any(|line| line.contains("undoable=true")));
    holds(&desk, "f-sent", "plan", "hello");
    assert_eq!(server(&desk, "f-drafts"), []);
    assert_eq!(sends(&desk), 1);
    end(app);
}

#[test]
fn quitting_in_the_undo_time_sends_the_mail_once() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    app.expect("toast shown");
    app.quit();
    // It went while my-mail quit, or it goes when it runs again; never both.
    let mut app = desk.app();
    app.expect("screen shown screen=\"accounts\"");
    holds(&desk, "f-sent", "plan", "hello");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(sends(&desk), 1);
    assert_eq!(server(&desk, "f-sent").len(), 1);
    assert_eq!(server(&desk, "f-drafts"), []);
    end(app);
}

#[test]
fn quitting_keeps_what_is_being_written() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    // At once: nothing of it was saved yet.
    app.quit();
    let mut app = desk.app();
    app.expect("screen shown screen=\"accounts\"");
    holds(&desk, "f-drafts", "plan", "hello");
    assert_eq!(sends(&desk), 0);
    end(app);
}

#[test]
fn a_reply_waits_above_its_message_and_is_kept_when_the_window_closes() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect("reply in the reading pane shown=true");
    app.focus("bodyArea");
    app.type_text("thanks");
    // Another message is read, and then the first one again.
    app.press(&[F6]);
    app.expect("focus moved item=");
    app.press(&[keysym::CONTROL, key(b'.')]);
    app.expect("reply in the reading pane shown=false");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'.')]);
    app.expect("reply in the reading pane shown=true");
    // Closing the main window keeps the reply first.
    app.keys.as_ref().unwrap().close_window();
    app.expect("reply in the reading pane shown=false");
    app.expect("closed cleanly");
    desk.wait_until("the reply is a draft", |desk| {
        let drafts = server(desk, "f-drafts");
        drafts.len() == 1 && drafts[0].1.contains("thanks")
    });
    assert_eq!(sends(&desk), 0);
}
