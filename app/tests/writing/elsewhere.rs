//! Another device changes a draft while it is written here.

use std::time::Duration;

use super::desk::{App, Desk, keysym};
use super::{end, go_back, holds, key, sends, server, start, write};

/// A mail that is saved on the server, whose subject another device changes then.
fn is_changed_there(desk: &Desk, app: &mut App) {
    write(app, "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    app.expect("draft state shown state=\"saved\"");
    holds(desk, "f-drafts", "plan", "hello");
    let mut mailbox = desk.graph.mailbox();
    let mut drafts = mailbox.messages.iter();
    let (id, _) = drafts.find(|(_, own)| own.folder == "f-drafts").unwrap();
    let id = id.clone();
    mailbox.rename(&id, "elsewhere");
}

fn subjects(desk: &Desk) -> Vec<String> {
    let drafts = server(desk, "f-drafts");
    let mut subjects: Vec<String> = drafts.into_iter().map(|(subject, _)| subject).collect();
    subjects.sort();
    subjects
}

#[test]
fn a_draft_changed_on_another_device_is_said_and_one_is_chosen() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    is_changed_there(&desk, &mut app);
    app.type_text("again");
    app.expect("draft notes shown recovered=false other=true");
    desk.wait_until("both are drafts", |desk| {
        subjects(desk) == ["elsewhere", "plan"]
    });
    // "Keep this one", after "Show the other".
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.expect("focus moved item=");
    while !super::back_tab(&mut app).contains("item=noticeOther ") {}
    app.press(&[keysym::SPACE]);
    app.expect("draft notes shown recovered=false other=false");
    holds(&desk, "f-drafts", "plan", "helloagain");
    assert_eq!(sends(&desk), 0);
    end(app);
}

#[test]
fn what_another_device_wrote_is_not_thrown_away_with_the_draft() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    is_changed_there(&desk, &mut app);
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'd')]);
    app.expect("writing windows shown windows=0");
    app.expect_all(&["toast shown", "undoable=true"]);
    go_back(&mut app);
    // It goes when it cannot be undone any more; the other version is found then, and it is said.
    std::thread::sleep(Duration::from_secs(30));
    app.expect_all(&["toast shown", "undoable=false", "kind=\"info\""]);
    assert_eq!(subjects(&desk), ["elsewhere"]);
    end(app);
}
