//! What somebody hears who writes with a screen reader and the keyboard alone.

use std::time::Duration;

use super::desk::keysym;
use super::files::chosen;
use super::outbox::{open_outbox, send};
use super::signatures::add_signature;
use super::waiting::write_with_slow_file;
use super::{end, go_back, key, sends, settle, start_aloud, tab, tab_to, write};

const ATTACH: [u32; 3] = [keysym::CONTROL, keysym::SHIFT, key(b'a')];
const LINK: [u32; 2] = [keysym::CONTROL, key(b'k')];

/// The store gives up on a lock after 5 s; closing tries it, then the server.
const NOT_KEPT: Duration = Duration::from_secs(12);

#[test]
fn files_are_heard_when_they_come_wait_and_fail() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    let slow = write_with_slow_file(&desk, &mut app);
    eyes.hears("announced: photos.zip attached");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    eyes.hears("announced: Will send when photos.zip is attached");
    app.quit();
    drop(slow);

    // The card says which file it was, and Esc goes from what can be done back to the list.
    let mut app = desk.app();
    app.expect_state("outbox shown", "rows=1 states=[\"failed\"]");
    open_outbox(&mut app);
    settle(&mut app);
    app.press(&[keysym::HOME]);
    desk.wait_until("the card names the file", |desk| {
        eyes.sees(desk, "photos.zip couldn't be uploaded.")
    });
    tab_to(&mut app, "outboxEdit");
    settle(&mut app);
    app.press(&[keysym::ESCAPE]);
    app.focus("outboxRows");

    // As a draft again it is said at once what is wrong with it.
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    super::go_to_new_window(&mut app);
    eyes.hears("announced: photos.zip: This wasn't copied completely.");
    assert_eq!(sends(&desk), 0);
    end(app);
}

#[test]
fn a_file_that_is_too_large_is_heard() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    write(&mut app, "plan", "hello");
    let path = chosen(&desk, "film.mov", b"");
    let film = std::fs::File::options().write(true).open(path).unwrap();
    film.set_len(200 << 20).unwrap();
    app.press(&ATTACH);
    eyes.hears("announced: film.mov: ");
    end(app);
}

#[test]
fn a_link_is_made_changed_and_removed_with_the_keyboard() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    write(&mut app, "plan", "see");
    app.press(&LINK);
    eyes.hears("focus: text \"Text\"");
    app.type_text("plan");
    app.press(&[keysym::RETURN]);
    eyes.hears("focus: text \"Address\"");
    app.type_text("x");
    app.press(&[keysym::RETURN]);
    eyes.hears("announced: This isn't an address a link can have");
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.type_text("example.com");
    app.press(&[keysym::RETURN]);
    eyes.hears("focus: text \"Message\"");
    app.press(&[keysym::LEFT]);
    desk.wait_until("the link has its bar", |desk| {
        eyes.sees(desk, "Remove link")
    });
    app.press(&LINK);
    eyes.hears("focus: text \"Address\"");
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.press(&[keysym::DELETE]);
    tab(&mut app);
    tab(&mut app);
    eyes.hears("focus: push button \"Remove link\"");
    app.press(&[keysym::RETURN]);
    eyes.hears("focus: text \"Message\"");
    desk.wait_until("the link is gone", |desk| !eyes.sees(desk, "Remove link"));

    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'd')]);
    app.expect("writing windows shown windows=0");
    eyes.hears("announced: Draft discarded");
    go_back(&mut app);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("writing windows shown windows=1");
    end(app);
}

#[test]
fn a_signature_and_a_draft_that_cannot_be_kept_are_heard() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    app.expected_warnings
        .push("a mail could not be written down");
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    add_signature(&mut app, "addFirstSignature", "long", "long-regards");
    tab_to(&mut app, "newChoice0");
    app.press(&[keysym::SPACE]);
    app.press(&[keysym::HOME]);
    app.press(&[keysym::RETURN]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");

    write(&mut app, "plan", "hello");
    // The name that was typed took the place of the one it came with.
    tab_to(&mut app, "signatureButton");
    eyes.hears("focus: button menu \"Signature: long\"");
    tab_to(&mut app, "signatureArea");
    eyes.hears("focus: text \"Signature\"");
    app.type_text("changed");
    app.press(&[keysym::CONTROL, key(b's')]);
    desk.wait_until("the changed signature is saved", |desk| {
        let drafts = super::server(desk, "f-drafts");
        drafts.len() == 1 && drafts[0].1.contains("changed")
    });

    // Neither here nor with Microsoft: closing asks, and Keep writing has the keyboard.
    desk.network(false);
    let lock = app.lock_the_store(&desk);
    app.type_text("more");
    app.press(&[keysym::CONTROL, key(b'w')]);
    std::thread::sleep(NOT_KEPT);
    eyes.hears("focus: push button \"Keep writing\"");
    assert!(eyes.sees(&desk, "This draft isn't saved"));
    app.press(&[keysym::RETURN]);
    eyes.hears("focus: text \"Signature\"");
    drop(lock);
    settle(&mut app);
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("writing windows shown windows=0");
    eyes.hears("announced: Draft kept on this computer");
    end(app);
}

/// The formatting bar says what is on at the cursor, whoever put it on, and what can be on at all.
#[test]
fn the_formatting_bar_says_what_is_on() {
    const SWITCHES: [&str; 6] = [
        "Bold",
        "Italic",
        "Underline",
        "Bulleted list",
        "Numbered list",
        "Quote",
    ];
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    let are_on = |on: &[&str]| {
        desk.wait_until(&format!("{on:?} are on, and no other"), |desk| {
            SWITCHES
                .iter()
                .all(|name| eyes.is_on(desk, name) == Some(on.contains(name)))
        });
    };
    write(&mut app, "plan", "hello");
    are_on(&[]);
    for name in ["Link", "Picture", "Text colour", "Clear formatting"] {
        assert_eq!(eyes.is_on(&desk, name), None, "{name} only does something");
    }
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.press(&[keysym::CONTROL, key(b'b')]);
    are_on(&["Bold"]);
    app.press(&[keysym::CONTROL, key(b'i')]);
    app.press(&[keysym::CONTROL, key(b'u')]);
    are_on(&["Bold", "Italic", "Underline"]);

    // From the bar: one Tab stop, the arrows inside it.
    tab(&mut app);
    eyes.hears("\"Bold\"");
    app.press(&[keysym::SPACE]);
    are_on(&["Italic", "Underline"]);
    for (name, on) in [
        ("Italic", &["Underline"][..]),
        ("Underline", &[]),
        ("Bulleted list", &["Bulleted list"]),
        ("Numbered list", &["Numbered list"]),
    ] {
        app.press(&[keysym::RIGHT]);
        eyes.hears(&format!("{name:?}"));
        app.press(&[keysym::SPACE]);
        are_on(on);
    }
    app.press(&[keysym::SPACE]);
    are_on(&[]);
    app.press(&[keysym::RIGHT]);
    eyes.hears("\"Quote\"");
    app.press(&[keysym::SPACE]);
    are_on(&["Quote"]);
    end(app);
}

#[test]
fn a_file_that_is_no_picture_is_refused_for_a_signature() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    add_signature(&mut app, "addFirstSignature", "long", "long-regards");
    chosen(&desk, "point.png", b"no picture at all");
    tab_to(&mut app, "formatBold");
    loop {
        app.press(&[keysym::RIGHT]);
        if app
            .expect("focus moved item=")
            .contains("item=formatPicture ")
        {
            break;
        }
    }
    app.press(&[keysym::SPACE]);
    eyes.hears("announced: This picture can't be shown in a signature.");
    end(app);
}

#[test]
fn a_message_that_cannot_be_deleted_is_not_said_to_be() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    app.expected_warnings
        .push("a command about a message was not done");
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    send(&mut app);
    open_outbox(&mut app);
    settle(&mut app);
    let lock = app.lock_the_store(&desk);
    app.press(&[keysym::DELETE]);
    std::thread::sleep(NOT_KEPT);
    eyes.hears(
        "announced: Couldn't delete the message: the disk may be full. It is still in the Outbox.",
    );
    drop(lock);
    settle(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect("outbox shown rows=0 states=[]");
    eyes.hears("announced: Message deleted");
    end(app);
}
