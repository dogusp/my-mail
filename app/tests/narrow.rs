//! One pane at a time (DESIGN §3.44) end to end, on a desk of its own ([`desk`]) with a screen as wide as the smallest window,
//! with the keyboard only: everything can be opened there, and one comes back to where one was.
//!
//! `MY_MAIL_PICTURES=<folder>` keeps a picture of each place, `MY_MAIL_THEME=dark` shows them dark.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::{App, Desk, first_sign_in, keysym};

const F10: u32 = 0xffc7;
const F1: u32 = 0xffbe;

const LISTED: &str = "where a message is read beside=false opened=false";
const OPENED: &str = "where a message is read beside=false opened=true";
const BESIDE: &str = "where a message is read beside=true opened=false";

const fn key(letter: u8) -> u32 {
    letter as u32
}

fn begin(desk: &Desk) -> App {
    let mut mailbox = desk.graph.mailbox();
    mailbox.fill("f-inbox", 6);
    for message in mailbox.messages.values_mut() {
        message.received *= 3_600;
    }
    drop(mailbox);
    let mut app = desk.app();
    desk.picture("01-first-start");
    first_sign_in(desk, &mut app);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

/// Everywhere once, and back to the list each time. The pictures are named after `size`.
fn look_round(desk: &Desk, app: &mut App, size: &str) {
    let picture = |name: &str| desk.picture(&format!("{size}-{name}"));
    app.press(&[keysym::HOME]);
    picture("list");

    app.press(&[keysym::CONTROL, key(b'b')]);
    app.focus("folderTree");
    picture("folders");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");

    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
    picture("message");
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.focus("bodyArea");
    picture("reply");
    app.press(&[keysym::ALT, keysym::LEFT]);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);

    for (keys, item, name) in [
        (&[F10][..], "menu-sync-now", "main-menu"),
        (&[keysym::MENU], "menu-reply", "row-menu"),
        (&[keysym::CONTROL, key(b'k')], "paletteField", "palette"),
        (&[F1], "shortcutField", "shortcuts"),
        (&[keysym::CONTROL, key(b'y')], "folderField", "go-to-folder"),
        (&[keysym::CONTROL, key(b'h')], "", "snooze"),
    ] {
        app.press(keys);
        app.expect(&format!("focus moved item={item}"));
        picture(name);
        app.press(&[keysym::ESCAPE]);
        app.focus("messageList");
    }

    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    picture("search-empty");
    app.type_text("subject");
    app.expect("search shown");
    app.press(&[keysym::DOWN]);
    app.focus("resultsControl");
    picture("results");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
    picture("result");
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[LISTED, "focus moved item=resultsControl "]);
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");

    app.press(&[keysym::CONTROL, key(b'2')]);
    app.focus("agendaWords");
    picture("agenda-empty");
    app.press(&[keysym::CONTROL, key(b'1')]);
    app.focus("messageList");
}

/// Each page of the settings from the list of them, and back to its line.
fn look_through_the_settings(desk: &Desk, app: &mut App, size: &str) {
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    desk.picture(&format!("{size}-settings"));
    for page in 0..PAGES {
        app.press(&[keysym::RETURN]);
        app.expect("focus moved item=");
        desk.picture(&format!("{size}-settings-{page}"));
        app.press(&[keysym::ESCAPE]);
        app.focus("settingsNavigation");
        app.press(&[keysym::DOWN]);
    }
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
}

/// How many pages the settings have so far.
const PAGES: usize = 8;

/// Tab until the keyboard is on `item`.
fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        if app
            .expect("focus moved item=")
            .contains(&format!("item={item} "))
        {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}

/// Settings → Appearance → Text size, five steps up: 150 %.
fn make_the_text_large(app: &mut App) {
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect("focus moved item=themeCards ");
    tab_to(app, "textSize");
    for _ in 0..STEPS {
        app.press(&[keysym::UP]);
    }
    for _ in 0..2 {
        app.press(&[keysym::ESCAPE]);
    }
    app.focus("messageList");
}

/// From 100 to 150 %.
const STEPS: usize = 5;

#[test]
fn everything_is_there_in_the_smallest_window() {
    let Some(desk) = Desk::with_screen((500, 560)) else {
        return;
    };
    let mut app = begin(&desk);
    look_round(&desk, &mut app, "100");
    look_through_the_settings(&desk, &mut app, "100");
    end(app);
}

#[test]
fn everything_is_there_with_the_largest_text() {
    let Some(desk) = Desk::with_screen((500, 560)) else {
        return;
    };
    let mut app = begin(&desk);
    make_the_text_large(&mut app);
    look_round(&desk, &mut app, "150");
    look_through_the_settings(&desk, &mut app, "150");
    end(app);
}

#[test]
fn the_panes_come_back_in_a_wider_window() {
    let Some(desk) = Desk::with_screen((1280, 800)) else {
        return;
    };
    if desk.is_wayland() {
        // Only the user makes a window there wider; the views' own tests do it (`tst_HiddenPane.qml`).
        return;
    }
    let mut app = begin(&desk);
    let width = |app: &App, width| app.keys.as_ref().unwrap().x11().resize(width);
    width(&app, 500);
    app.expect(LISTED);
    app.press(&[keysym::RETURN]);
    app.expect_each(&[OPENED, "focus moved item=readingScroller "]);
    // The message that was open stands beside the list.
    width(&app, 1000);
    app.expect(BESIDE);
    desk.picture("wide-again");
    // With the keyboard on it, it stays when there is room for one only; from the list, the list does.
    width(&app, 500);
    app.expect(OPENED);
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);
    width(&app, 1000);
    app.expect(BESIDE);
    width(&app, 500);
    app.expect(LISTED);
    end(app);
}

/// What is open stays open and keeps the keyboard while the window gets narrow and wide, and Esc closes the topmost first.
#[test]
fn what_is_open_stays_while_the_window_changes() {
    let Some(desk) = Desk::with_screen((1280, 800)) else {
        return;
    };
    if desk.is_wayland() {
        // As above: `tst_HiddenPane.qml` and `tst_SettingsDialog.qml` do it there.
        return;
    }
    let mut app = begin(&desk);
    let width = |app: &App, width| app.keys.as_ref().unwrap().x11().resize(width);
    app.press(&[keysym::RETURN]);
    app.focus("readingScroller");

    // A menu over the message.
    app.press(&[F10]);
    app.focus("menu-sync-now");
    width(&app, 500);
    app.expect(OPENED);
    desk.picture("menu-narrow");
    width(&app, 1000);
    app.expect(BESIDE);
    width(&app, 500);
    app.expect(OPENED);
    // It still has the keyboard, and gives it back to the message.
    app.press(&[keysym::ESCAPE]);
    app.focus("readingScroller");
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[LISTED, "focus moved item=messageList "]);
    width(&app, 1000);
    app.expect(BESIDE);

    // The agenda, and the list of mail behind it.
    app.press(&[keysym::CONTROL, key(b'2')]);
    app.focus("agendaWords");
    width(&app, 500);
    app.expect(LISTED);
    width(&app, 1000);
    app.expect(BESIDE);
    app.press(&[keysym::CONTROL, key(b'1')]);
    app.focus("messageList");

    // The card over a page of the settings.
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    tab_to(&mut app, "addAccount");
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    width(&app, 500);
    app.expect(LISTED);
    desk.picture("card-narrow");
    app.press(&[keysym::ESCAPE]);
    app.focus("addAccount");
    desk.picture("card-closed");
    app.press(&[keysym::ESCAPE]);
    app.focus("settingsNavigation");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    end(app);
}
