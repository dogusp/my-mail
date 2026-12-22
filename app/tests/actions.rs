//! What the user does to messages and folders, end to end, on a desk of its own ([`desk`]) with a
//! mailbox on the fake Microsoft Graph and the keyboard only: each action shows at once, reaches the
//! server, and `Ctrl+Z` brings back exactly what was there; also for many messages, offline, and
//! when the server refuses.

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
    first_sign_in(&desk, &mut app);
    app.expect(&rows(ALL));
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    Some((desk, app))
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

#[test]
fn deleting_for_good_asks_first() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::SHIFT, keysym::DELETE]);
    app.expect("question asking=true");
    // Cancel has the keyboard: Return deletes nothing.
    app.press(&[keysym::RETURN]);
    app.expect_each(&["question asking=false", "focus moved item=messageList "]);
    assert_eq!(desk.graph.mailbox().messages[NEWEST].folder, "f-inbox");

    app.press(&[keysym::SHIFT, keysym::DELETE]);
    app.expect("question asking=true");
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
    app.expect("folder being named row=-1");
    desk.wait_until("it is there", |desk| named(desk, "alpha").is_some());

    // In the folder pane: `End` is on the last folder, "Folder clients"; one up is "alpha".
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    app.press(&[keysym::END]);
    app.press(&[keysym::UP]);
    app.press(&[F2]);
    app.focus("renameInput");
    app.type_text("beta");
    app.press(&[keysym::RETURN]);
    app.expect("folder being named row=-1");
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
