//! The Outbox: what waits for the network, what Microsoft refused, what may have gone out, and what is
//! deleted from it.

use std::time::Duration;

use super::desk::fake::Trouble;
use super::desk::{App, keysym};
use super::{end, go_back, go_to_new_window, sends, server, settle, start, tab_to, write};

/// What the log says of a message whose sending went wrong.
const LOST: &str = "a message was not sent, or nobody knows";

/// The Outbox in the folder pane, below All inboxes, Flagged and Drafts.
pub(super) fn open_outbox(app: &mut App) {
    let mut panes = Vec::new();
    while !panes
        .last()
        .is_some_and(|pane: &String| pane.contains("item=folderTree "))
    {
        assert!(panes.len() < 9, "F6 never comes to the folders: {panes:#?}");
        panes.push(super::next_pane(app));
    }
    app.press(&[keysym::HOME]);
    for _ in 0..3 {
        app.press(&[keysym::DOWN]);
    }
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "outbox on screen shown=true rows=1",
        "focus moved item=outboxRows ",
    ]);
}

/// Writes a mail and presses Send; the keyboard is in the main window again.
pub(super) fn send(app: &mut App) {
    write(app, "plan", "hello");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(app);
}

fn outbox_is(app: &mut App, states: &str) {
    app.expect_state("outbox shown", &format!("rows=1 states=[\"{states}\"]"));
}

fn outbox_is_empty(app: &mut App) {
    app.expect_state("outbox shown", "rows=0 states=[]");
}

#[test]
fn a_mail_waits_for_the_network_and_goes_by_itself() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    send(&mut app);
    outbox_is(&mut app, "offline");
    open_outbox(&mut app);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(sends(&desk), 0);
    desk.network(true);
    app.expect_each(&[
        "outbox shown rows=0 states=[]",
        "outbox on screen shown=false",
    ]);
    assert_eq!(sends(&desk), 1);
    assert_eq!(server(&desk, "f-sent").len(), 1);
    assert_eq!(server(&desk, "f-drafts"), []);
    end(app);
}

/// Without the reading pane a message of the Outbox stands in its list's place too, until it has gone out.
#[test]
fn without_the_reading_pane_a_waiting_mail_opens_in_the_list_s_place() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let read = |opened: bool| format!("where a message is read beside=false opened={opened}");
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    send(&mut app);
    outbox_is(&mut app, "offline");
    app.press(&[keysym::CONTROL, keysym::SHIFT, u32::from(b'b')]);
    app.expect(&read(false));
    open_outbox(&mut app);
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&read(true), "focus moved item=outboxEdit "]);
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[&read(false), "focus moved item=outboxRows "]);
    app.press(&[keysym::RETURN]);
    app.expect(&read(true));
    desk.network(true);
    app.expect_each(&[
        "outbox on screen shown=false",
        &read(false),
        "focus moved item=messageList ",
    ]);
    assert_eq!(sends(&desk), 1);
    end(app);
}

#[test]
fn a_result_over_the_outbox_is_read_and_stays_when_the_mail_goes_out() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let read = |opened: bool| format!("where a message is read beside=false opened={opened}");
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    send(&mut app);
    outbox_is(&mut app, "offline");
    app.press(&[keysym::CONTROL, keysym::SHIFT, u32::from(b'b')]);
    app.expect(&read(false));
    open_outbox(&mut app);
    app.press(&[keysym::CONTROL, u32::from(b'e')]);
    app.focus("searchBoxField");
    app.type_text("inbox");
    app.expect_state("search shown", "state=\"rows\" messages=3 ");
    app.press(&[keysym::DOWN]);
    app.focus("resultsControl");
    app.expect_state("message shown", "state=\"none\"");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&read(true), "focus moved item=readingScroller "]);
    app.expect_state("message shown", "messages=1 ");
    let mark = app.seen.len();
    desk.network(true);
    outbox_is_empty(&mut app);
    assert_eq!(sends(&desk), 1);
    std::thread::sleep(Duration::from_secs(1));
    app.drain();
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains(&read(false)))
    );
    // Nothing waits any more: under the results is the list.
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[&read(false), "focus moved item=resultsControl "]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    end(app);
}

#[test]
fn a_refused_mail_is_tried_again_or_edited() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let refuse = || {
        let trouble = Trouble::Refused(400, "ErrorInvalidRecipients");
        desk.graph.mailbox().write_fails("/send", 1, trouble);
    };
    app.expected_warnings.push(LOST);
    refuse();
    send(&mut app);
    outbox_is(&mut app, "failed");
    open_outbox(&mut app);
    // "Try again" is the second of its buttons, and Microsoft refuses it once more.
    refuse();
    tab_to(&mut app, "outboxAction1");
    app.press(&[keysym::SPACE]);
    outbox_is(&mut app, "waiting");
    outbox_is(&mut app, "failed");
    assert_eq!(server(&desk, "f-sent"), []);
    // "Edit and send".
    tab_to(&mut app, "outboxAction0");
    app.press(&[keysym::SPACE]);
    app.expect_each(&[
        "outbox shown rows=0 states=[]",
        "writing windows shown windows=1",
    ]);
    go_to_new_window(&mut app);
    app.focus("bodyArea");
    app.type_text("more");
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let text = &server(&desk, "f-sent")[0].1;
    assert!(text.contains("hello") && text.contains("more"));
    assert_eq!(server(&desk, "f-drafts"), []);
    end(app);
}

/// my-mail looks in Sent Items for more than a minute before it says that it does not know.
#[test]
#[ignore = "takes minutes"]
fn a_mail_nobody_knows_the_end_of_is_sent_again_only_by_the_user() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.expected_warnings.push(LOST);
    // The answer to Send is lost, and the mail is nowhere to be found afterwards.
    let mut mailbox = desk.graph.mailbox();
    mailbox.write_fails("/send", 1, Trouble::DoneAndNowhere);
    drop(mailbox);
    send(&mut app);
    desk.wait_up_to(Duration::from_mins(7), "my-mail gives up looking", |_| {
        let lines = app.drain();
        lines
            .iter()
            .any(|line| line.contains("states=[\"unsure\"]"))
    });
    let before = sends(&desk);
    open_outbox(&mut app);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(sends(&desk), before, "never again by itself");
    // "Look in Sent Items again" is first and finds nothing; "Send again" is next.
    tab_to(&mut app, "outboxAction1");
    app.press(&[keysym::SPACE]);
    outbox_is_empty(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    assert_eq!(sends(&desk), before + 1);
    end(app);
}

#[test]
fn a_mail_whose_answer_is_lost_is_found_and_not_sent_twice() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.expected_warnings.push(LOST);
    let mut mailbox = desk.graph.mailbox();
    mailbox.write_fails("/send", 1, Trouble::DoneButFailed);
    drop(mailbox);
    send(&mut app);
    outbox_is_empty(&mut app);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(sends(&desk), 1);
    assert_eq!(server(&desk, "f-sent").len(), 1);
    end(app);
}

#[test]
fn a_waiting_mail_is_deleted_and_brought_back() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    send(&mut app);
    outbox_is(&mut app, "offline");
    open_outbox(&mut app);
    settle(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect_each(&["outbox shown rows=0 states=[]", "toast shown"]);
    // Undo brings it back to where it was.
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("outbox shown rows=1 states=[\"offline\"]");
    open_outbox(&mut app);
    settle(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect("outbox shown rows=0 states=[]");
    desk.network(true);
    app.expect("sync state shown state=\"synced\"");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(sends(&desk), 0);
    assert_eq!(server(&desk, "f-sent"), []);
    assert_eq!(server(&desk, "f-drafts"), []);
    end(app);
}
