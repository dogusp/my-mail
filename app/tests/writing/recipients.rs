//! Whom a mail goes to, with the keys alone: people that are suggested, chips that are walked, taken out and changed, a blind copy, and
//! Send when nobody is there or there is no subject.

use super::desk::{App, Desk, keysym};
use super::{end, go_back, go_to_new_window, key, sends, server, start, start_aloud, tab_to};

const BACKSPACE: u32 = 0xff08;
const SEND: [u32; 2] = [keysym::CONTROL, keysym::RETURN];

/// Ctrl+N; the keyboard is in To of the new window.
fn new_mail(app: &mut App) {
    app.press(&[keysym::CONTROL, key(b'n')]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(app);
    app.focus("toInput");
}

/// Types an address at example.com, without what makes a chip of it.
fn type_address(app: &App, name: &str) {
    app.type_text(name);
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.com");
}

/// The addresses in a field of the only mail in this folder on the server.
pub(super) fn addresses(desk: &Desk, folder: &str, field: &str) -> Vec<String> {
    let mailbox = desk.graph.mailbox();
    let mut inside = mailbox
        .messages
        .values()
        .filter(|message| message.folder == folder);
    let message = inside.next().expect("a message is there");
    assert!(inside.next().is_none(), "one message only");
    let people = message.properties[field].as_array().unwrap().iter();
    people
        .map(|one| one["emailAddress"]["address"].as_str().unwrap().to_owned())
        .collect()
}

/// Send, which nothing holds up: the window goes, and the mail is in Sent Items once.
fn goes(desk: &Desk, app: &mut App) {
    app.press(&SEND);
    app.expect("writing windows shown windows=0");
    go_back(app);
    desk.wait_until("the mail is sent", |desk| server(desk, "f-sent").len() == 1);
    assert_eq!(sends(desk), 1);
}

#[test]
fn people_are_suggested_walked_changed_and_taken_out_with_the_keys() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    new_mail(&mut app);
    // Somebody who wrote: the first line is marked by itself, and Enter takes it.
    app.type_text("some");
    desk.wait_until("the one who wrote is suggested", |desk| {
        eyes.sees(desk, "Someone, someone@example.com")
    });
    app.press(&[keysym::RETURN]);
    // Enter, a comma and Tab make chips of what is typed.
    type_address(&app, "sam");
    app.press(&[keysym::RETURN]);
    type_address(&app, "kim");
    app.press(&[key(b',')]);

    // The keys walk along them.
    app.press(&[keysym::LEFT]);
    app.focus("toChip2");
    app.press(&[keysym::HOME]);
    app.focus("toChip0");
    eyes.hears("\"Someone, someone@example.com\"");
    app.press(&[keysym::END]);
    app.focus("toInput");
    app.press(&[keysym::LEFT]);
    app.focus("toChip2");
    app.press(&[keysym::LEFT]);
    app.focus("toChip1");
    eyes.hears("\"sam@example.com\"");
    // Sam goes; the keyboard is on whoever stands there now.
    app.press(&[keysym::DELETE]);
    app.focus("toChip1");
    eyes.hears("\"kim@example.com\"");
    // Kim is changed: the address is in the field again, all of it marked.
    app.press(&[keysym::RETURN]);
    app.focus("toInput");
    type_address(&app, "pat");
    app.press(&[keysym::RETURN]);
    app.press(&[keysym::LEFT]);
    app.focus("toChip1");
    eyes.hears("\"pat@example.com\"");
    // The last one goes, and the field has the keyboard.
    app.press(&[BACKSPACE]);
    app.focus("toInput");
    type_address(&app, "lou");
    app.press(&[keysym::TAB]);

    tab_to(&mut app, "subjectInput");
    app.type_text("plan");
    goes(&desk, &mut app);
    let to = addresses(&desk, "f-sent", "toRecipients");
    assert_eq!(to, ["someone@example.com", "lou@example.com"]);
    end(app);
}

#[test]
fn a_blind_copy_goes_as_one() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    new_mail(&mut app);
    type_address(&app, "sam");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'c')]);
    app.focus("ccInput");
    type_address(&app, "kim");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'b')]);
    app.focus("bccInput");
    type_address(&app, "pat");
    app.press(&[keysym::RETURN]);
    app.press(&[keysym::TAB]);
    app.focus("subjectInput");
    app.type_text("plan");
    goes(&desk, &mut app);
    for (field, who) in [
        ("toRecipients", "sam@example.com"),
        ("ccRecipients", "kim@example.com"),
        ("bccRecipients", "pat@example.com"),
    ] {
        assert_eq!(addresses(&desk, "f-sent", field), [who], "{field}");
    }
    end(app);
}

/// Send stops where something is missing, and the keyboard is at it: nobody to write to, then no subject, which "Send anyway" allows.
#[test]
fn send_leads_to_what_is_missing_and_goes_without_a_subject_when_told_to() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    new_mail(&mut app);
    tab_to(&mut app, "bodyArea");
    app.type_text("hello");
    app.press(&SEND);
    app.expect_each(&[
        "draft question shown ask=\"\" field=\"to\"",
        "focus moved item=toInput ",
    ]);
    eyes.hears("announced: Add at least one recipient.");

    type_address(&app, "sam");
    app.press(&[keysym::RETURN]);
    app.press(&SEND);
    app.expect_each(&[
        "draft question shown ask=\"subject\" field=\"\"",
        "focus moved item=subjectInput ",
    ]);
    eyes.hears("announced: This message has no subject.");
    assert_eq!(sends(&desk), 0);
    tab_to(&mut app, "noticeOther");
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("the mail is sent", |desk| server(desk, "f-sent").len() == 1);
    let (subject, text) = server(&desk, "f-sent").remove(0);
    assert!(subject.is_empty() && text.contains("hello"), "{subject:?}");
    assert_eq!(sends(&desk), 1);
    end(app);
}

/// The other answer: a subject that is typed takes the question away, and Send asks no more.
#[test]
fn a_subject_that_is_typed_answers_the_question() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    new_mail(&mut app);
    type_address(&app, "sam");
    app.press(&[keysym::RETURN]);
    app.press(&SEND);
    app.expect_each(&[
        "draft question shown ask=\"subject\" field=\"\"",
        "focus moved item=subjectInput ",
    ]);
    app.type_text("plan");
    app.expect("draft question shown ask=\"\" field=\"\"");
    goes(&desk, &mut app);
    assert_eq!(server(&desk, "f-sent")[0].0, "plan");
    end(app);
}
