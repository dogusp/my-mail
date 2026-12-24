//! Several mails at once: two windows, a reply that gets its own, and what stands half typed in a field
//! when a window closes.

use super::desk::{App, keysym};
use super::{end, go_back, go_to_new_window, key, open_draft, sends, server, start, tab_to, write};

#[test]
fn two_mails_are_written_side_by_side() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "first", "one");
    go_back(&mut app);
    write(&mut app, "second", "two");
    // Back in the first, which has its own text and stays when the second goes.
    let switch = |app: &mut App| app.keys.as_mut().unwrap().switch_to(0);
    switch(&mut app);
    app.type_text("more");
    switch(&mut app);
    app.type_text("again");
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("writing windows shown windows=1");
    switch(&mut app);
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("both are drafts", |desk| {
        let drafts = server(desk, "f-drafts");
        let holds = |subject: &str, text: &str| {
            let mut own = drafts.iter().filter(|(own, _)| own == subject);
            own.next().is_some_and(|(_, html)| html.contains(text)) && own.next().is_none()
        };
        drafts.len() == 2 && holds("first", "onemore") && holds("second", "twoagain")
    });
    assert_eq!(sends(&desk), 0);
    end(app);
}

#[test]
fn a_reply_moves_to_its_own_window_with_all_of_it() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect("reply in the reading pane shown=true");
    app.focus("bodyArea");
    app.type_text("thanks");
    tab_to(&mut app, "popOutButton");
    app.press(&[keysym::SPACE]);
    app.expect_each(&[
        "reply in the reading pane shown=false",
        "writing windows shown windows=1",
    ]);
    go_to_new_window(&mut app);
    app.focus("bodyArea");
    app.type_text("again");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let text = &server(&desk, "f-sent")[0].1;
    assert!(text.contains("thanks") && text.contains("again"), "{text}");
    assert_eq!(server(&desk, "f-drafts"), []);
    assert_eq!(sends(&desk), 1);
    end(app);
}

#[test]
fn a_half_typed_recipient_is_kept_when_the_window_closes() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'n')]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    app.focus("toInput");
    app.type_text("sam");
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.com");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'c')]);
    app.focus("ccInput");
    // Not an address yet.
    app.type_text("jo");
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("the draft is on the server", |desk| {
        server(desk, "f-drafts").len() == 1
    });
    let draft = {
        let mailbox = desk.graph.mailbox();
        let mut messages = mailbox.messages.values();
        let found = messages.find(|message| message.folder == "f-drafts");
        found.unwrap().clone()
    };
    let to = &draft.properties["toRecipients"];
    assert_eq!(to[0]["emailAddress"]["address"], "sam@example.com");
    // Opened again it has what was typed, and it cannot be sent to "jo".
    open_draft(&mut app);
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect_each(&[
        "draft question shown ask=\"\" field=\"cc\"",
        "focus moved item=ccInput ",
    ]);
    assert_eq!(sends(&desk), 0);
    end(app);
}

/// Nobody waits for a field: the letters typed as soon as the window has the keyboard are all there.
#[test]
fn what_is_typed_into_a_new_window_at_once_is_in_it() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    for (at, name) in ["sam", "alex", "kim"].into_iter().enumerate() {
        app.press(&[keysym::CONTROL, key(b'n')]);
        go_to_new_window(&mut app);
        // The keyboard has left the main window; whether a field has it is not asked.
        app.expect("main window active active=false");
        app.type_text(name);
        app.press(&[keysym::SHIFT, key(b'2')]);
        app.type_text("example.com");
        app.press(&[keysym::RETURN]);
        tab_to(&mut app, "subjectInput");
        app.type_text("plan");
        app.press(&[keysym::CONTROL, key(b's')]);
        desk.wait_until("the draft has its reader", |desk| {
            let mailbox = desk.graph.mailbox();
            let wanted = format!("{name}@example.com");
            mailbox
                .messages
                .values()
                .filter(|one| one.folder == "f-drafts")
                .count()
                == at + 1
                && format!("{:?}", mailbox.messages).contains(&wanted)
        });
        app.press(&[keysym::CONTROL, key(b'w')]);
        app.expect("writing windows shown windows=0");
        go_back(&mut app);
    }
    end(app);
}
