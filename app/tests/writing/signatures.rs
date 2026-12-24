//! Signatures: which one a mail gets says the account it is written from, and whether it answers.

use std::sync::atomic::Ordering;

use super::desk::{App, Desk, choose_microsoft, keysym, open_accounts};
use super::{end, go_back, key, next_pane, server, start, tab_to, write};

/// A signature with this name and text, from Settings → Writing with the keyboard on `button`.
pub(super) fn add_signature(app: &mut App, button: &str, name: &str, text: &str) {
    tab_to(app, button);
    app.press(&[keysym::SPACE]);
    app.focus("signatureNameField");
    app.type_text(name);
    tab_to(app, "signatureEditor");
    app.type_text(text);
}

/// Chooses the row `row` of the drop-down `button`.
fn choose(app: &mut App, button: &str, row: usize) {
    tab_to(app, button);
    app.press(&[keysym::SPACE]);
    app.press(&[keysym::HOME]);
    for _ in 0..row {
        app.press(&[keysym::DOWN]);
    }
    app.press(&[keysym::RETURN]);
}

/// The text of the only mail with this subject in a folder.
fn text_of(desk: &Desk, folder: &str, subject: &str) -> String {
    let mut own = server(desk, folder);
    own.retain(|(is, _)| is == subject);
    assert_eq!(own.len(), 1, "one mail with the subject {subject}");
    own.remove(0).1
}

/// The database is busy when a signature is made: what is typed meanwhile is the new one's all the same.
#[test]
fn a_name_and_a_text_typed_at_once_are_the_new_signature_s() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    tab_to(&mut app, "addFirstSignature");
    let lock = app.lock_the_store(&desk);
    app.press(&[keysym::SPACE]);
    app.type_text("lon");
    drop(lock);
    app.type_text("g");
    tab_to(&mut app, "signatureEditor");
    app.type_text("regards");
    tab_to(&mut app, "newChoice0");
    app.press(&[keysym::SPACE]);
    app.press(&[keysym::HOME]);
    app.press(&[keysym::RETURN]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    desk.wait_until("the draft has the signature", |desk| {
        let drafts = server(desk, "f-drafts");
        drafts.len() == 1 && drafts[0].1.contains("regards")
    });
    end(app);
    let kept = desk.signatures();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].0, "long");
    assert!(kept[0].1.contains("regards"));
}

#[test]
fn a_new_signature_that_cannot_be_written_down_loses_nothing() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.expected_warnings
        .push("a signature could not be written");
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    tab_to(&mut app, "addFirstSignature");
    let lock = app.lock_the_store(&desk);
    app.press(&[keysym::SPACE]);
    app.focus("signatureNameField");
    app.type_text("long");
    tab_to(&mut app, "signatureEditor");
    app.type_text("regards");
    app.expect("toast shown");
    drop(lock);
    // The page is left, and what was typed with it. "Try again" is the toast's button.
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    let mut panes = (0..8).map(|_| next_pane(&mut app));
    assert!(panes.any(|place| place.contains("item=toastAction ")));
    app.press(&[keysym::RETURN]);
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    desk.wait_until("the draft is saved", |desk| {
        server(desk, "f-drafts").len() == 1
    });
    end(app);
    let kept = desk.signatures();
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].0, "long");
    assert!(kept[0].1.contains("regards"));
}

#[test]
fn a_mail_gets_the_signature_of_its_account_and_kind() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    open_accounts(&mut app);
    desk.person.store(1, Ordering::SeqCst);
    tab_to(&mut app, "addAccount");
    app.press(&[keysym::RETURN]);
    choose_microsoft(&mut app);
    app.expect("accounts shown count=2");
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the second account is saved", |desk| {
        desk.token(1).is_some()
    });
    // The card goes by itself.
    app.focus("accountList");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    // Accounts, Appearance, Mail, Writing.
    app.press(&[keysym::HOME]);
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    add_signature(&mut app, "addFirstSignature", "long", "long-regards");
    add_signature(&mut app, "addSignature", "short", "short-regards");
    choose(&mut app, "newChoice0", 0);
    choose(&mut app, "replyChoice0", 1);
    choose(&mut app, "newChoice1", 1);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");

    // A new mail from the first account, and what the other account makes of it.
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    desk.wait_until("it is saved with its signature", |desk| {
        let own = server(desk, "f-drafts");
        own.len() == 1 && own[0].1.contains("hello") && own[0].1.contains("long-regards")
    });
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);

    write(&mut app, "other", "hello");
    tab_to(&mut app, "accountButton");
    app.press(&[keysym::SPACE]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect("draft sender shown account=1 signature=1");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 2);
    let text = text_of(&desk, "f-sent", "other");
    assert!(
        text.contains("hello") && text.contains("short-regards") && !text.contains("long-regards"),
        "{text}"
    );

    // A reply.
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect("reply in the reading pane shown=true");
    app.focus("bodyArea");
    app.type_text("thanks");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("reply in the reading pane shown=false");
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 3);
    let mut sent = server(&desk, "f-sent");
    sent.retain(|(_, text)| text.contains("thanks"));
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.contains("short-regards"), "{}", sent[0].1);
    end(app);
}
