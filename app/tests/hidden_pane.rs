//! The main window without its reading pane (DESIGN §3.1), end to end, on a desk of its own ([`desk`]) with a
//! mailbox on the fake Microsoft Graph: what is only chosen stays unread on the server, what is opened stands in
//! the list's place, and one comes back to the same row.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use std::sync::atomic::Ordering;
use std::time::Duration;

use desk::pointer::Eyes;
use desk::{App, Desk, first_sign_in, keysym};

const BACKSPACE: u32 = 0xff08;
const F10: u32 = 0xffc7;
const ALT: u32 = 0xffe9;
const ALL: u32 = 6;

const fn key(letter: u8) -> u32 {
    letter as u32
}

fn message(number: u32) -> String {
    format!("f-inbox-{number:04}")
}

/// Six messages an hour apart, the newest on top; the two oldest are one conversation.
fn fill(desk: &Desk) {
    let mut mailbox = desk.graph.mailbox();
    mailbox.fill("f-inbox", ALL);
    for (id, message) in &mut mailbox.messages {
        message.received *= 3_600;
        if id == "f-inbox-0000" || id == "f-inbox-0001" {
            "c-talk".clone_into(&mut message.conversation);
        }
    }
}

/// A desk with somebody who sees what is on the screen; none where AT-SPI is not installed.
fn with_eyes() -> Option<(Desk, Eyes, App)> {
    let mut desk = Desk::new()?;
    let Some(eyes) = Eyes::open(&mut desk) else {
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

fn click(app: &App, place: (i32, i32)) {
    app.keys.as_ref().unwrap().click(place);
}

fn begin(desk: &Desk) -> App {
    fill(desk);
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    app.expect("list shown state=\"rows\" rows=5 ");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app
}

fn start() -> Option<(Desk, App)> {
    let desk = Desk::new()?;
    let app = begin(&desk);
    Some((desk, app))
}

const LISTED: &str = "where a message is read beside=false opened=false";
const OPENED: &str = "where a message is read beside=false opened=true";
const BESIDE: &str = "where a message is read beside=true opened=false";

fn toggle(app: &App) {
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'b')]);
}

/// `row` is chosen with the keys, by going down to it from the top; another one was before.
fn choose(app: &mut App, row: usize) {
    app.press(&[keysym::HOME]);
    for _ in 0..row {
        app.press(&[keysym::DOWN]);
    }
    app.expect(&format!("message selected row={row}"));
}

fn is_read(desk: &Desk, number: u32) -> bool {
    desk.graph.mailbox().messages[&message(number)].read
}

fn becomes_read(desk: &Desk, number: u32) {
    desk.wait_until("it is read on the server", |desk| is_read(desk, number));
}

/// Long enough for what is read to reach the server.
fn wait_for_nothing() {
    std::thread::sleep(Duration::from_millis(1_500));
}

/// Settings → Mail → "After archiving, deleting or moving": the choice `down` lines below the first.
fn after_removing(app: &mut App, down: usize) {
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..2 {
        app.press(&[keysym::DOWN]);
    }
    app.expect("settings section shown section=\"Mail\"");
    for tab in 0.. {
        assert!(tab < 40, "Tab never reaches the setting");
        app.press(&[keysym::TAB]);
        if app.expect("focus moved item=").contains("item=afterMove ") {
            break;
        }
    }
    // The menu opens on its first line.
    app.press(&[keysym::DOWN]);
    app.expect("focus moved item= kind=MenuItem");
    for _ in 0..down {
        app.press(&[keysym::DOWN]);
    }
    app.press(&[keysym::RETURN]);
    app.focus("afterMove");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

#[test]
fn what_is_only_chosen_is_not_read() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    becomes_read(&desk, 5);
    toggle(&app);
    app.expect(LISTED);
    choose(&mut app, 2);
    wait_for_nothing();
    assert!(
        !is_read(&desk, 4) && !is_read(&desk, 3),
        "the arrows only choose"
    );

    // Enter opens it, and only it counts as read. Esc and Alt+Left lead back to its row.
    for back in [&[keysym::ESCAPE][..], &[ALT, keysym::LEFT]] {
        app.press(&[keysym::RETURN]);
        app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
        becomes_read(&desk, 3);
        app.press(back);
        app.expect_each(&[LISTED, "focus moved item=messageList "]);
    }
    assert!(!is_read(&desk, 4));

    // The next one in the open message is read too; in the list it is only chosen.
    app.press(&[keysym::RETURN]);
    app.expect(OPENED);
    app.press(&[keysym::CONTROL, key(b'.')]);
    app.expect("message selected row=3");
    becomes_read(&desk, 2);
    app.press(&[keysym::ESCAPE]);
    app.expect(LISTED);
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'.')]);
    app.expect("message selected row=2");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'.')]);
    app.expect("message selected row=1");
    wait_for_nothing();
    assert!(!is_read(&desk, 4));

    // It is as it was at the next start, in the list.
    app.quit();
    let mut app = desk.app();
    app.expect("focus moved item=messageList ");
    choose(&mut app, 1);
    wait_for_nothing();
    assert!(!is_read(&desk, 4));
    app.press(&[keysym::RETURN]);
    app.expect(OPENED);
    becomes_read(&desk, 4);
    // Shown again, the message stands beside the list, and what is chosen is read as before.
    toggle(&app);
    app.expect(BESIDE);
    end(app);
}

#[test]
fn after_archiving_it_goes_on_as_the_setting_says() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    toggle(&app);
    app.expect(LISTED);
    let archive = |app: &mut App, number: u32| {
        app.press(&[BACKSPACE]);
        desk.wait_until("it is archived", |desk| {
            desk.graph.mailbox().messages[&message(number)].folder == "f-archive"
        });
    };
    // The next one: the older one, below. In the list it is only chosen.
    archive(&mut app, 5);
    wait_for_nothing();
    assert!(!is_read(&desk, 4), "only chosen");
    app.press(&[keysym::RETURN]);
    app.expect(OPENED);
    becomes_read(&desk, 4);
    archive(&mut app, 4);
    becomes_read(&desk, 3);
    app.press(&[keysym::ESCAPE]);
    app.expect(LISTED);

    // The previous one: 3, 2, and the conversation of 1 and 0 are left.
    after_removing(&mut app, 1);
    choose(&mut app, 1);
    app.press(&[keysym::RETURN]);
    app.expect(OPENED);
    becomes_read(&desk, 2);
    archive(&mut app, 2);
    wait_for_nothing();
    assert!(!is_read(&desk, 1), "the one above was opened, not this");
    app.press(&[keysym::ESCAPE]);
    app.expect(LISTED);

    // Nothing: one is back in the list.
    after_removing(&mut app, 2);
    app.press(&[keysym::HOME]);
    app.press(&[keysym::RETURN]);
    app.expect(OPENED);
    archive(&mut app, 3);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);
    wait_for_nothing();
    assert!(!is_read(&desk, 1));

    // The last one leaves nothing to open whatever the setting.
    app.press(&[keysym::HOME]);
    app.press(&[keysym::RETURN]);
    app.expect(OPENED);
    app.press(&[keysym::DELETE]);
    app.expect_each(&[" rows=0 filter", LISTED]);
    end(app);
}

#[test]
fn an_answer_from_the_list_opens_its_message() {
    let Some((desk, eyes, mut app)) = with_eyes() else {
        return;
    };
    toggle(&app);
    app.expect(LISTED);
    // One message.
    choose(&mut app, 1);
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect_each(&[OPENED, "focus moved item=bodyArea"]);
    app.type_text("hello");
    becomes_read(&desk, 4);
    // Shown and hidden while it is written, it keeps its place and the keyboard. With the button: here
    // Ctrl+Shift+B is Bcc's.
    click(&app, eyes.place(&desk, "Show the reading pane"));
    app.expect(BESIDE);
    app.type_text("there");
    click(&app, eyes.place(&desk, "Hide the reading pane"));
    app.expect(OPENED);
    app.type_text("again");
    // Back in the list the draft is kept, as when another message is chosen.
    app.press(&[ALT, keysym::LEFT]);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);
    desk.wait_until("the draft is kept", |desk| {
        let drafts = desk.graph.mailbox().written("f-drafts");
        drafts
            .iter()
            .any(|(_, text)| text.contains("hellothereagain"))
    });

    // A conversation: which of its messages is answered is known when it is read.
    choose(&mut app, 4);
    assert!(!is_read(&desk, 1));
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect_each(&[OPENED, "focus moved item=bodyArea"]);
    app.press(&[ALT, keysym::LEFT]);
    app.expect(LISTED);

    // Taken back before anything of it was read: the answer doesn't bring the message back.
    choose(&mut app, 2);
    let mark = app.seen.len();
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.press(&[ALT, keysym::LEFT]);
    app.expect(LISTED);
    wait_for_nothing();
    app.drain();
    let said = |line: &&String| line.contains("where a message is read");
    let last = app.seen[mark..].iter().rfind(said);
    assert!(last.is_some_and(|line| line.contains(LISTED)), "{last:?}");
    end(app);
}

/// The keyboard is in the window that opened last.
fn close_new_window(app: &mut App) {
    app.keys.as_mut().unwrap().go_to_new_window();
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("message windows windows=0");
    app.keys.as_mut().unwrap().go_back();
}

#[test]
fn a_click_opens_and_a_double_click_leaves_the_list() {
    let Some((desk, eyes, mut app)) = with_eyes() else {
        return;
    };
    let toggle_place = eyes.place(&desk, "Hide the reading pane");
    click(&app, toggle_place);
    app.expect(LISTED);
    let row = eyes.row(&desk, "Subject f-inbox-0003");
    click(&app, row);
    app.expect(OPENED);
    becomes_read(&desk, 3);
    let back = eyes.place(&desk, "Back to Inbox");
    click(&app, back);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);

    // The first press opens it, the second counts for the row all the same.
    for words in ["Subject f-inbox-0003", "Subject f-inbox-0001"] {
        let row = eyes.row(&desk, words);
        std::thread::sleep(Duration::from_millis(600));
        app.drain();
        for _ in 0..2 {
            click(&app, row);
        }
        app.expect_each(&[LISTED, "message windows windows=1"]);
        desk.wait_until("the list stays", |desk| {
            eyes.sees(desk, "Hide the folder list")
        });
        close_new_window(&mut app);
    }

    // The main menu is under its button, and each line does what its command does.
    app.press(&[F10]);
    app.focus("menu-sync-now");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    let lines = eyes.place(&desk, "Main menu");
    click(&app, lines);
    desk.wait_until("the menu shows", |desk| eyes.sees(desk, "About my-mail"));
    app.press(&[keysym::END]);
    app.focus("menu-about");
    app.press(&[keysym::RETURN]);
    app.expect("settings section shown section=\"About\"");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    end(app);
}

/// Searches for `text` from anywhere, in place of what was searched for.
fn search(app: &mut App, text: &str) {
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.type_text(text);
    app.expect("state=\"rows\" messages=1 ");
}

/// Its only result, in the place of the results.
fn open_result(app: &mut App) {
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
}

#[test]
fn a_new_search_shows_its_results_over_the_one_that_was_opened() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    toggle(&app);
    app.expect(LISTED);
    search(&mut app, "0003");
    open_result(&mut app);
    becomes_read(&desk, 3);
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.type_text("0004");
    app.expect(LISTED);
    app.expect_state("search shown", "state=\"rows\" messages=1 ");
    wait_for_nothing();
    app.press(&[keysym::DOWN]);
    app.focus("resultsControl");
    assert!(!is_read(&desk, 4), "only chosen");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
    becomes_read(&desk, 4);

    // The same words again: Down goes back to the results that the message covers.
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.press(&[keysym::DOWN]);
    app.expect_each(&[LISTED, "focus moved item=resultsControl "]);
    end(app);
}

#[test]
fn what_is_open_stays_under_the_calendar() {
    let Some((_desk, mut app)) = start() else {
        return;
    };
    toggle(&app);
    app.expect(LISTED);
    choose(&mut app, 1);
    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
    let mark = app.seen.len();
    app.press(&[keysym::CONTROL, key(b'2')]);
    // The calendar is empty: its words have the keyboard (DESIGN §4.3).
    app.focus("agendaWords");
    wait_for_nothing();
    app.press(&[keysym::CONTROL, key(b'1')]);
    app.focus("readingScroller");
    assert!(!app.seen[mark..].iter().any(|line| line.contains(LISTED)));
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);
    end(app);
}

#[test]
fn a_message_whose_account_is_removed_covers_nothing() {
    let Some((_desk, mut app)) = start() else {
        return;
    };
    toggle(&app);
    app.expect(LISTED);
    for of_a_search in [false, true] {
        if of_a_search {
            search(&mut app, "0003");
            open_result(&mut app);
        } else {
            choose(&mut app, 1);
            app.press(&[keysym::RETURN]);
            app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
        }
        wait_for_nothing();
        desk::open_accounts(&mut app);
        app.press(&[keysym::DELETE]);
        app.expect_each(&["accounts shown count=0", LISTED]);
        app.press(&[keysym::CONTROL, keysym::Z]);
        app.expect("accounts shown count=1");
        app.press(&[keysym::ESCAPE]);
        // Without an account the search ends too.
        app.focus("messageList");
    }
    end(app);
}

#[test]
fn a_result_whose_account_is_removed_leaves_the_others() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    // The second account sees the same mailbox.
    desk::open_accounts(&mut app);
    desk.person.store(1, Ordering::SeqCst);
    for _ in 0..2 {
        app.press(&[keysym::TAB]);
    }
    app.focus("addAccount");
    app.press(&[keysym::RETURN]);
    desk::choose_microsoft(&mut app);
    app.expect_each(&[
        "accounts shown count=2",
        "sign-in finished with_account=true",
    ]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    toggle(&app);
    app.expect(LISTED);
    // The Inboxes of both: what is behind the results stays when one of the accounts goes.
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    app.press(&[keysym::HOME]);
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "list shown state=\"rows\" rows=10 ",
        "focus moved item=messageList ",
    ]);
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.type_text("0003");
    app.expect_state("search shown", "state=\"rows\" messages=2 ");
    open_result(&mut app);
    wait_for_nothing();
    desk::open_accounts(&mut app);
    // The first of the results is the second account's.
    app.press(&[keysym::END]);
    app.press(&[keysym::DELETE]);
    app.expect_each(&["accounts shown count=1", LISTED]);
    app.expect_state("search shown", "state=\"rows\" messages=1 ");
    app.press(&[keysym::ESCAPE]);
    app.focus("resultsControl");
    open_result(&mut app);
    end(app);
}

#[test]
fn a_result_of_the_search_opens_in_the_same_place() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    toggle(&app);
    app.expect(LISTED);
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.type_text("0003");
    app.expect("state=\"rows\" messages=1 ");
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    wait_for_nothing();
    assert!(!is_read(&desk, 3), "only chosen");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
    becomes_read(&desk, 3);
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[LISTED, "focus moved item=resultsControl "]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    end(app);
}
