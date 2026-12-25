//! What was being written when my-mail crashed is open again at the next start (DESIGN §3.24).

use super::desk::{App, Desk, keysym};
use super::waiting::crash;
use super::{end, go_back, go_to_new_window, key, sends, server, start, tab_to, write};

const SAVE: [u32; 2] = [keysym::CONTROL, key(b's')];
const SEND: [u32; 2] = [keysym::CONTROL, keysym::RETURN];

/// Crashes, and starts again: the window with the draft is there, and has the keyboard.
fn crash_and_start(desk: &Desk, mut old: App) -> App {
    crash(desk, &mut old);
    // The X server starts anew when its last client goes: the test's own connection stays meanwhile.
    let mut app = desk.app();
    drop(old);
    app.expect_each(&[
        "writing windows shown windows=1",
        "draft notes shown recovered=true",
    ]);
    go_to_new_window(&mut app);
    app.expect_state("focus moved item=", "item=bodyArea ");
    app
}

/// Its bar is closed with the keys, and the mail is finished and goes: once, with what was written before and after.
fn finish(desk: &Desk, app: &mut App, before: &str) {
    tab_to(app, "noticeDismiss");
    app.press(&[keysym::RETURN]);
    app.expect("draft notes shown recovered=false");
    tab_to(app, "bodyArea");
    app.type_text("more");
    app.press(&SEND);
    app.expect("writing windows shown windows=0");
    go_back(app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let text = &server(desk, "f-sent")[0].1;
    assert!(text.contains(before) && text.contains("more"), "{text}");
    assert_eq!(server(desk, "f-drafts"), []);
    assert_eq!(sends(desk), 1);
}

#[test]
fn a_mail_is_open_again_after_a_crash_and_is_finished() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    app.press(&SAVE);
    app.expect("draft state shown state=\"saved\"");
    let mut app = crash_and_start(&desk, app);
    finish(&desk, &mut app, "hello");
    assert_eq!(server(&desk, "f-sent")[0].0, "plan");
    end(app);
}

/// The message it answered is not on screen then, so the reply comes in a window of its own.
#[test]
fn a_reply_from_the_pane_is_open_again_after_a_crash() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect("reply in the reading pane shown=true");
    app.focus("bodyArea");
    app.type_text("thanks");
    app.press(&SAVE);
    app.expect("draft state shown state=\"saved\"");
    let mut app = crash_and_start(&desk, app);
    finish(&desk, &mut app, "thanks");
    end(app);
}
