//! What the user does to messages and folders, end to end, on a desk of its own ([`desk`]) with a
//! mailbox on the fake Microsoft Graph and the keyboard only: each action shows at once, reaches the
//! server, and `Ctrl+Z` brings back exactly what was there; also for many messages, offline, and
//! when the server refuses. Only dragging needs the pointer.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::{App, Desk, fake, first_sign_in, keysym};
use fake::{Message, Trouble};

const BACKSPACE: u32 = 0xff08;
const INSERT: u32 = 0xff63;
const F2: u32 = 0xffbf;
const ALL: usize = 6;

const fn key(letter: u8) -> u32 {
    letter as u32
}

/// Six messages, the newest on top, and a folder of the user's own with one in it.
fn start() -> Option<(Desk, App)> {
    let desk = Desk::new()?;
    let app = begin(&desk);
    Some((desk, app))
}

fn begin(desk: &Desk) -> App {
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.fill("f-inbox", u32::try_from(ALL).unwrap());
        for message in mailbox.messages.values_mut() {
            message.received *= 3_600;
        }
        mailbox.add_folder("clients", fake::ROOT);
        mailbox.fill("clients", 1);
        let category = ("cat-1", "Travel", "preset7");
        mailbox
            .categories
            .push((category.0.into(), category.1.into(), category.2.into()));
    }
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    app.expect(&rows(ALL));
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app
}

fn rows(count: usize) -> String {
    format!("state=\"rows\" rows={count} filter")
}

/// The newest message.
const NEWEST: &str = "f-inbox-0005";

/// Waits until the server has the newest message like this.
fn server(desk: &Desk, what: &str, check: impl Fn(&Message) -> bool) {
    desk.wait_until(what, |desk| {
        let mailbox = desk.graph.mailbox();
        mailbox.messages.get(NEWEST).is_some_and(&check)
    });
}

fn server_folder(desk: &Desk, folder: &str) {
    server(desk, folder, |message| message.folder == folder);
}

fn undo(app: &App) {
    app.press(&[keysym::CONTROL, keysym::Z]);
}

/// Finds a command in the palette by one word and runs it.
fn palette(app: &mut App, word: &str) {
    app.press(&[keysym::CONTROL, key(b'k')]);
    app.focus("paletteField");
    app.type_text(word);
    app.press(&[keysym::RETURN]);
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

#[test]
fn one_message_goes_and_comes_back() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    // The key, and the folder it goes to.
    for (keys, folder) in [(BACKSPACE, "f-archive"), (keysym::DELETE, "f-deleted")] {
        app.press(&[keys]);
        app.expect_each(&[&rows(ALL - 1), "toast shown"]);
        server_folder(&desk, folder);
        undo(&app);
        app.expect(&rows(ALL));
        server_folder(&desk, "f-inbox");
        app.press(&[keysym::HOME]);
    }

    // "Move to…", with the folder found by typing.
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'v')]);
    app.focus("folderField");
    app.type_text("clients");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&rows(ALL - 1), "toast shown"]);
    server_folder(&desk, "clients");
    undo(&app);
    app.expect(&rows(ALL));
    server_folder(&desk, "f-inbox");

    // Junk, from the palette.
    app.press(&[keysym::HOME]);
    palette(&mut app, "junk");
    app.expect_each(&["command command=\"junk\"", &rows(ALL - 1)]);
    server_folder(&desk, "f-junk");
    undo(&app);
    app.expect(&rows(ALL));
    server_folder(&desk, "f-inbox");

    // Snoozed until the first time that is offered.
    app.press(&[keysym::HOME]);
    app.press(&[keysym::CONTROL, key(b'h')]);
    app.expect("command command=\"snooze\"");
    app.expect("focus moved item=time-");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&rows(ALL - 1), "toast shown"]);
    desk.wait_until("it is snoozed on the server", |desk| {
        let mailbox = desk.graph.mailbox();
        mailbox.messages[NEWEST].folder != "f-inbox"
    });
    undo(&app);
    app.expect(&rows(ALL));
    server_folder(&desk, "f-inbox");
    end(app);
}

#[test]
fn a_message_is_marked_and_unmarked() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    // Opening it read it.
    server(&desk, "it is read", |message| message.read);
    app.press(&[keysym::CONTROL, key(b'u')]);
    server(&desk, "unread again", |message| !message.read);
    app.press(&[keysym::CONTROL, key(b'q')]);
    server(&desk, "read", |message| message.read);
    undo(&app);
    server(&desk, "the reading undone", |message| !message.read);

    app.press(&[INSERT]);
    server(&desk, "flagged", |message| message.flag == "flagged");
    app.press(&[INSERT]);
    server(&desk, "the flag cleared", |message| {
        message.flag == "notFlagged"
    });
    undo(&app);
    server(&desk, "flagged again", |message| message.flag == "flagged");
    undo(&app);
    server(&desk, "no flag", |message| message.flag == "notFlagged");

    palette(&mut app, "categories");
    app.expect("command command=\"categories\"");
    app.focus("categoryField");
    app.type_text("travel");
    app.press(&[keysym::RETURN]);
    server(&desk, "a category", |message| {
        message.categories == ["Travel"]
    });
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    undo(&app);
    server(&desk, "none", |message| message.categories.is_empty());
    end(app);
}

/// Whoever is faster than the reading: a message that is still shown as unread, or was read just now, stays
/// unread with the key.
#[test]
fn a_message_is_kept_unread_right_after_it_is_opened() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    for row in 1..ALL {
        app.press(&[keysym::DOWN]);
        app.press(&[keysym::CONTROL, key(b'u')]);
        app.expect_all(&["message selected", &format!("row={row}")]);
    }
    // The last of them stays open for a while.
    app.expect("body=\"text\"");
    std::thread::sleep(std::time::Duration::from_secs(3));
    let unread = || {
        let mailbox = desk.graph.mailbox();
        let inbox = mailbox.messages.values();
        inbox
            .filter(|one| one.folder == "f-inbox" && !one.read)
            .count()
    };
    desk.wait_until("all but the first are unread", |_| unread() == ALL - 1);
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(unread(), ALL - 1);
    end(app);
}

#[test]
fn deleting_for_good_asks_first() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::SHIFT, keysym::DELETE]);
    app.expect("question asking=true");
    // Cancel has the keyboard once the question is open: Return deletes nothing.
    app.focus("confirmCancel");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["question asking=false", "focus moved item=messageList "]);
    assert_eq!(desk.graph.mailbox().messages[NEWEST].folder, "f-inbox");

    app.press(&[keysym::SHIFT, keysym::DELETE]);
    app.expect("question asking=true");
    app.focus("confirmCancel");
    app.press(&[keysym::TAB]);
    app.focus("confirmAct");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["question asking=false", &rows(ALL - 1)]);
    desk.wait_until("it is gone for good", |desk| {
        desk.graph.mailbox().destroyed == [NEWEST]
    });
    end(app);
}

#[test]
fn many_messages_offline_and_online_again() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let in_folder = |desk: &Desk, folder: &str| {
        let mailbox = desk.graph.mailbox();
        let messages = mailbox.messages.values();
        messages.filter(|message| message.folder == folder).count()
    };
    // Three of them, with the keys.
    app.press(&[keysym::SHIFT, keysym::DOWN]);
    app.press(&[keysym::SHIFT, keysym::DOWN]);
    app.expect("messages selected count=3");
    app.press(&[BACKSPACE]);
    app.expect_each(&[&rows(ALL - 3), "toast shown", "messages selected count=0"]);
    desk.wait_until("three are archived", |desk| {
        in_folder(desk, "f-archive") == 3
    });
    undo(&app);
    app.expect(&rows(ALL));
    desk.wait_until("they are back", |desk| in_folder(desk, "f-inbox") == ALL);

    // Everything, without a network: it shows at once and the server knows nothing of it.
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    app.press(&[keysym::CONTROL, key(b'a')]);
    app.expect(&format!("messages selected count={ALL}"));
    app.press(&[keysym::DELETE]);
    app.expect_each(&[" rows=0 filter", "toast shown"]);
    assert_eq!(in_folder(&desk, "f-inbox"), ALL);
    undo(&app);
    app.expect(&rows(ALL));
    app.press(&[keysym::HOME]);
    app.press(&[BACKSPACE]);
    app.expect(&rows(ALL - 1));
    desk.network(true);
    app.expect("sync state shown state=\"synced\"");
    server_folder(&desk, "f-archive");
    assert_eq!(in_folder(&desk, "f-inbox"), ALL - 1, "only that one went");
    assert_eq!(in_folder(&desk, "f-deleted"), 0);
    end(app);
}

#[test]
fn what_the_server_refuses_comes_back() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let refused = Trouble::Refused(403, "ErrorAccessDenied");
    let part = format!("/messages/{NEWEST}/move");
    desk.graph.mailbox().write_fails(&part, 1, refused);
    app.press(&[BACKSPACE]);
    app.expect_each(&["an action was refused failed=1", "error=true"]);
    server_folder(&desk, "f-inbox");
    // "Try again" is the toast's button.
    app.press(&[keysym::F6]);
    app.press(&[keysym::F6]);
    app.press(&[keysym::F6]);
    app.focus("toastAction");
    app.press(&[keysym::RETURN]);
    app.expect(&rows(ALL - 1));
    server_folder(&desk, "f-archive");
    end(app);
}

#[test]
fn a_folder_is_made_named_and_deleted() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let named = |desk: &Desk, name: &str| {
        let mailbox = desk.graph.mailbox();
        let mut folders = mailbox.folders.iter();
        let found = folders.find(|(_, folder)| folder.name == name);
        found.map(|(id, folder)| (id.clone(), folder.parent.clone()))
    };
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'e')]);
    app.expect("folder being named");
    app.focus("renameInput");
    app.type_text("alpha");
    app.press(&[keysym::RETURN]);
    // Enter ends the name and opens nothing: the keyboard stays in the folder pane.
    app.expect_each(&["folder being named row=-1", "focus moved item=folderTree "]);
    desk.wait_until("it is there", |desk| named(desk, "alpha").is_some());

    // `End` is on the last folder, "Folder clients"; one up is "alpha".
    app.press(&[keysym::END]);
    app.press(&[keysym::UP]);
    app.press(&[F2]);
    app.focus("renameInput");
    app.type_text("beta");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["folder being named row=-1", "focus moved item=folderTree "]);
    desk.wait_until("it has its new name", |desk| {
        named(desk, "beta").is_some() && named(desk, "alpha").is_none()
    });

    app.press(&[keysym::DELETE]);
    app.expect("toast shown");
    desk.wait_until("it is in Deleted Items", |desk| {
        named(desk, "beta").is_some_and(|(_, parent)| parent == "f-deleted")
    });
    undo(&app);
    desk.wait_until("it is back", |desk| {
        named(desk, "beta").is_some_and(|(_, parent)| parent == fake::ROOT)
    });
    end(app);
}

/// The system's own drag, with its real files: into an answer, whose window takes files from anywhere, and then into a folder, where
/// they are the messages again.
#[test]
fn dragged_messages_are_files_and_still_messages_over_the_folders() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let Some(eyes) = desk::pointer::Eyes::open(&mut desk) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must have at-spi2-core for this test"
        );
        eprintln!("skipped: at-spi2-core is not installed");
        return;
    };
    let mut app = begin(&desk);
    let mail = b"Subject: Subject f-inbox-0005\r\n\r\nBody of f-inbox-0005\r\n";
    let answer = wiremock::ResponseTemplate::new(200).set_body_raw(mail.to_vec(), "text/plain");
    let value = format!("GET /messages/{NEWEST}/$value");
    desk.graph.mailbox().serve(&value, answer);
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.focus("bodyArea");
    let row = eyes.row(&desk, "Subject f-inbox-0005");
    let answer = eyes.place(&desk, "Message");
    let folder = eyes.place_of(&desk, "the folder clients", |_, said| {
        said.contains("clients")
    });
    let drag = |app: &mut App, to: (i32, i32)| {
        let hold = |app: &App| {
            let keys = app.keys.as_ref().unwrap();
            keys.point(row);
            keys.button(true);
            for step in 1..=6 {
                keys.point((row.0 + step * 6, row.1 + step * 2));
            }
        };
        hold(app);
        app.expect("dragged messages shown files=1");
        std::thread::sleep(std::time::Duration::from_millis(300));
        let keys = app.keys.as_ref().unwrap();
        for part in 1..=8 {
            let way = |from: i32, to: i32| from + (to - from) * part / 8;
            keys.point((way(row.0, to.0), way(row.1, to.1)));
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        keys.button(false);
        app.expect("dragged messages shown files=0");
    };
    drag(&mut app, answer);
    app.expect("draft files shown");
    desk.wait_until("the message is attached as a file", |desk| {
        eyes.sees(desk, "Subject f-inbox-0005.eml")
    });
    drag(&mut app, folder);
    server_folder(&desk, "clients");
    end(app);
}

#[test]
fn a_message_is_saved_as_a_file_and_its_source_is_read() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let mail = b"Subject: Subject f-inbox-0005\r\n\r\nBody of f-inbox-0005\r\n";
    let answer = wiremock::ResponseTemplate::new(200).set_body_raw(mail.to_vec(), "text/plain");
    let value = format!("GET /messages/{NEWEST}/$value");
    // First the server does not have it for us.
    let refused = fake::error(503, "ServiceUnavailable");
    desk.graph.mailbox().serve(&value, refused);
    palette(&mut app, "raw");
    app.expect("message source state=\"failed\"");
    desk.graph.mailbox().serve(&value, answer);
    app.focus("emptyPictureAction");
    app.press(&[keysym::SPACE]);
    app.expect("message source state=\"shown\"");
    app.focus("sourceText");
    app.press(&[keysym::ESCAPE]);
    app.expect("message source state=\"\"");

    let saved = desk.folder.join("home/Plans.eml");
    desk.choices.lock().unwrap().push(saved.clone());
    palette(&mut app, "eml");
    app.expect_each(&["command command=\"save-as\"", "toast shown"]);
    assert_eq!(std::fs::read(&saved).unwrap(), mail);

    // The same in the message's own window, and an action that closes it.
    app.press(&[keysym::CONTROL, key(b'o')]);
    app.expect("message windows windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    // More, at the end of its toolbar.
    app.focus("readingScroller");
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.expect("focus moved item=reply");
    app.press(&[keysym::END]);
    app.focus("moreActions");
    app.press(&[keysym::SPACE]);
    app.focus("menu-categories");
    for below in [
        "flag-date",
        "move-to-other",
        "junk",
        "save-as",
        "view-source",
    ] {
        app.press(&[keysym::DOWN]);
        app.focus(&format!("menu-{below}"));
    }
    app.press(&[keysym::RETURN]);
    app.expect("message source state=\"shown\"");
    app.focus("sourceText");
    app.press(&[keysym::ESCAPE]);
    app.expect("message source state=\"\"");
    app.press(&[BACKSPACE]);
    app.expect_each(&["message windows windows=0", &rows(ALL - 1)]);
    server_folder(&desk, "f-archive");
    end(app);
}

#[test]
fn an_account_is_read_and_favourites_and_flags_have_their_order() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    // Two favourites: "clients", which has a message, and Archive, which is empty.
    for (word, shown) in [
        ("clients", rows(1)),
        ("archive", "state=\"empty\"".to_owned()),
    ] {
        app.press(&[keysym::CONTROL, key(b'y')]);
        app.focus("folderField");
        app.type_text(word);
        app.press(&[keysym::RETURN]);
        app.expect(&shown);
        palette(&mut app, "favourite");
        app.expect("command command=\"add-favourite\"");
    }
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'i')]);
    app.expect(&rows(ALL));
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    // Under All inboxes, Flagged and Drafts: the first moves down, and the other is there.
    let third = |app: &App| {
        app.press(&[keysym::HOME]);
        for _ in 0..3 {
            app.press(&[keysym::DOWN]);
        }
    };
    third(&app);
    app.drain();
    app.press(&[keysym::ALT, keysym::DOWN]);
    app.expect("folders shown");
    third(&app);
    app.press(&[keysym::RETURN]);
    app.expect("state=\"empty\"");

    // The account's row is under the favourites; its menu reads all of it.
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    third(&app);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::MENU]);
    app.focus("menu-collapse");
    // Some were opened meanwhile, and so read.
    let before = {
        let mailbox = desk.graph.mailbox();
        mailbox.messages.values().filter(|one| !one.read).count()
    };
    assert!(before > 1);
    app.press(&[keysym::DOWN]);
    app.focus("menu-mark-all-read");
    app.press(&[keysym::RETURN]);
    app.expect("toast shown");
    let unread = |desk: &Desk| {
        let mailbox = desk.graph.mailbox();
        mailbox.messages.values().filter(|one| !one.read).count()
    };
    desk.wait_until("all of it is read", |desk| unread(desk) == 0);
    undo(&app);
    desk.wait_until("what was unread is again", |desk| unread(desk) == before);
    end(app);
}
