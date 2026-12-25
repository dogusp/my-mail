//! Labels in place of categories (DESIGN §3.35, §3.36), end to end on a desk of its own ([`desk`]) with the keyboard only: their rows in
//! the folder list, a label's own list, moving to one, a new one inside another, and which of them the folder list shows.
//!
//! The mailbox is written into the store before my-mail starts, as Google would have answered it, and nobody is signed in: no server is
//! there, so everything is done on this computer and waits. What reaches Gmail is tested in `crates/gmail` and `crates/provider`.
//!
//! `MY_MAIL_PICTURES=<folder>` keeps pictures, `MY_MAIL_THEME=dark` shows them dark, `MY_MAIL_DESK=wayland` is without an X server.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::{App, Desk, keysym};
use my_mail_model::{
    AppRegistration, Capabilities, CategoryColour, CategoryName, ClaimedAddress, Classification,
    DeltaCursor, DisplayName, FlagStatus, FolderName, FolderRole, Identity, Importance, Mailbox,
    NewAccess, NewAccount, Permissions, Place, Places, Preview, RemoteFolder, RemoteMessage,
    Subject, Timestamp, Whereabouts,
};
use my_mail_store::{FolderChange, FolderPage, MailboxChange, MailboxPage, RemoteCategory, Store};

const HOUR: i64 = 3_600_000;

const fn key(letter: u8) -> u32 {
    letter as u32
}

fn name(text: &str) -> CategoryName {
    CategoryName::new(text).unwrap()
}

fn account() -> NewAccount {
    NewAccount {
        identity: Identity::Google("1101694844".parse().unwrap()),
        address: "alex@example.com".parse().unwrap(),
        display_name: DisplayName::new("Alex Morgan"),
        registration: AppRegistration::MyMail,
        access: NewAccess::Gmail,
        capabilities: Some(Capabilities::GMAIL),
        permissions: Permissions::default(),
        folders: my_mail_model::ConfirmedFolders::default(),
    }
}

/// Message `number`, the higher the newer, in the Inbox or only in All Mail.
fn mail(number: i64, subject: &str, inbox: bool, labels: &[&str]) -> MailboxChange {
    let person = |name: &str, address: &str| Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    };
    let at = Timestamp::from_unix_millis(Timestamp::now().unix_millis() - (10 - number) * HOUR);
    let message = RemoteMessage {
        server_id: format!("message-{number}").parse().unwrap(),
        conversation: Some(format!("thread-{number}").parse().unwrap()),
        from: Some(person("Lena Fischer", "lena@example.org")),
        sender: None,
        to: vec![person("Alex Morgan", "alex@example.com")],
        cc: Vec::new(),
        subject: Subject::new(subject),
        preview: Preview::new("The timetable is below, tell me what suits you."),
        received_at: at,
        sent_at: Some(at),
        read: number % 2 == 0,
        draft: false,
        flag: FlagStatus::NotFlagged,
        flag_dates: None,
        categories: labels.iter().map(|label| name(label)).collect(),
        importance: Importance::Normal,
        has_attachments: false,
        meeting: None,
        classification: Classification::Focused,
        size: Some(4_000),
        protection: None,
    };
    let places: Places = inbox.then_some(Place::Inbox).into_iter().collect();
    MailboxChange::Upsert {
        message: Box::new(message),
        internet_id: None,
        place: Whereabouts::Places(places),
    }
}

/// Four messages in the Inbox, two that are only in All Mail, and labels, one of them inside another.
async fn fill(store: &Store) {
    let account = store.add_account(account()).await.unwrap().id;
    let folder = |(id, name, role): (&str, &str, FolderRole)| RemoteFolder {
        server_id: id.parse().unwrap(),
        parent: None,
        name: FolderName::new(name),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    };
    let folders = [
        ("INBOX", "Inbox", FolderRole::Inbox),
        ("DRAFT", "Drafts", FolderRole::Drafts),
        ("SENT", "Sent", FolderRole::SentItems),
        ("all-mail", "All Mail", FolderRole::Archive),
        ("SPAM", "Spam", FolderRole::JunkEmail),
        ("TRASH", "Bin", FolderRole::DeletedItems),
    ];
    let page = FolderPage {
        changes: folders.map(folder).map(FolderChange::Upsert).into(),
        cursor: DeltaCursor::Done("folders".parse().unwrap()),
    };
    store.apply_folder_page(account, page).await.unwrap();
    let label = |(id, text, colour): (&str, &str, u8)| RemoteCategory {
        server_id: id.parse().unwrap(),
        name: name(text),
        colour: CategoryColour::preset(colour).unwrap(),
    };
    let labels = [
        ("Label_1", "Family", 4),
        ("Label_2", "Receipts", 1),
        ("Label_3", "Travel", 7),
        ("Label_4", "Travel/Norway", 9),
    ];
    let labels = labels.map(label).into();
    store.set_categories(account, labels).await.unwrap();
    let changes = vec![
        mail(9, "Ferry times", true, &["Travel/Norway", "Travel"]),
        mail(8, "Dinner on Sunday", true, &["Family"]),
        mail(7, "Your order", true, &[]),
        mail(6, "Garden plans", true, &[]),
        mail(5, "Cabin booked", false, &["Travel"]),
        mail(4, "Photos", false, &["Family"]),
    ];
    let page = MailboxPage {
        changes,
        cursor: DeltaCursor::Done("history".parse().unwrap()),
    };
    store.apply_mailbox_page(account, page).await.unwrap();
}

fn rows(count: usize) -> String {
    format!("state=\"rows\" rows={count} filter")
}

/// Works in the store of the app, which may be running.
fn in_store<T>(desk: &Desk, work: impl AsyncFnOnce(&Store) -> T) -> T {
    let mail = desk.folder.join("data").join("my-mail");
    desk.runtime.block_on(async move {
        let store = Store::open(mail).await.unwrap();
        let result = work(&store).await;
        store.close().await.unwrap();
        result
    })
}

/// The labels as they are kept: the name, and whether the folder list shows it.
fn labels(desk: &Desk) -> Vec<(String, bool)> {
    in_store(desk, async |store| {
        let account = store.accounts().await.unwrap()[0].id;
        let all = store.categories(account).await.unwrap();
        all.into_iter()
            .map(|one| (one.name.as_str().to_owned(), one.shown))
            .collect()
    })
}

fn start(desk: &Desk) -> App {
    in_store(desk, fill);
    let mut app = desk.app();
    app.expect(&rows(4));
    app.press(&[keysym::CONTROL, key(b'1')]);
    app
}

fn undo(app: &App) {
    app.press(&[keysym::CONTROL, keysym::Z]);
}

/// Down in a menu until the keyboard is on `item`, then runs it.
fn choose(app: &mut App, item: &str) {
    for _ in 0..30 {
        app.press(&[keysym::DOWN]);
        if app
            .expect("focus moved item=")
            .contains(&format!("item={item} "))
        {
            app.press(&[keysym::RETURN]);
            return;
        }
    }
    panic!("the menu has no {item}");
}

/// "Go to folder…", with the place found by typing.
fn go_to(app: &mut App, place: &str) {
    app.press(&[keysym::CONTROL, key(b'y')]);
    app.focus("folderField");
    app.type_text(place);
    app.press(&[keysym::RETURN]);
}

/// From pane to pane until the keyboard is on `item`.
fn step_to(app: &mut App, item: &str) {
    app.drain();
    for _ in 0..8 {
        app.press(&[keysym::F6]);
        if app
            .expect("focus moved item=")
            .contains(&format!("item={item} "))
        {
            return;
        }
    }
    panic!("F6 never reaches {item}");
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

#[test]
fn a_message_goes_to_a_label_and_comes_off_it() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    desk.picture("labels-1-main");
    // Out of the Inbox and under the label, and back.
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'v')]);
    app.focus("folderField");
    desk.picture("labels-2-move");
    app.type_text("receipts");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&rows(3), "toast shown"]);
    desk.picture("labels-3-moved");
    go_to(&mut app, "receipts");
    app.expect(&rows(1));
    undo(&app);
    app.expect("toast shown");
    go_to(&mut app, "inbox");
    app.expect(&rows(4));

    // A label's own list has its messages from everywhere; archived, one stays in it.
    go_to(&mut app, "family");
    app.expect(&rows(2));
    // The list of Receipts was empty after Undo, so the keyboard went to the filters; they are right before the list.
    step_to(&mut app, "filterChips");
    app.press(&[keysym::TAB]);
    app.focus("messageList");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    desk.picture("labels-4-list");
    app.press(&[keysym::MENU]);
    app.expect("focus moved item=menu-");
    desk.picture("labels-5-menu");
    choose(&mut app, "menu-remove-label");
    app.expect_each(&[&rows(1), "toast shown"]);
    desk.picture("labels-6-removed");
    undo(&app);
    app.expect(&rows(2));
    end(app);
}

#[test]
fn the_folder_list_shows_the_labels_that_are_ticked() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    go_to(&mut app, "family");
    app.expect(&rows(2));
    // From the label's own menu to its account's page.
    step_to(&mut app, "folderTree");
    app.press(&[keysym::MENU]);
    app.expect("focus moved item=menu-");
    desk.picture("labels-7-row-menu");
    choose(&mut app, "menu-account-settings");
    app.focus("settingsBack");
    let mut found = false;
    for _ in 0..30 {
        app.press(&[keysym::TAB]);
        found = app
            .expect("focus moved item=")
            .contains("item=change-labels ");
        if found {
            break;
        }
    }
    assert!(found, "Tab never reaches the labels");
    desk.picture("labels-8-page");
    app.press(&[keysym::RETURN]);
    app.focus("labelsField");
    app.press(&[keysym::SPACE]);
    app.expect("folders shown");
    desk.picture("labels-9-choose");
    let shown = |desk: &Desk| labels(desk).into_iter().find(|(name, _)| name == "Family");
    desk.wait_until("Family is hidden", |desk| {
        shown(desk) == Some(("Family".to_owned(), false))
    });
    app.press(&[keysym::ESCAPE]);
    app.focus("change-labels");
    end(app);
}

#[test]
fn a_new_label_goes_into_another() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::MENU]);
    app.expect("focus moved item=menu-");
    choose(&mut app, "menu-categories");
    app.focus("categoryField");
    desk.picture("labels-10-picker");
    app.type_text("oslo");
    app.press(&[keysym::RETURN]);
    app.expect("focus moved item=fieldInput");
    desk.picture("labels-11-new");
    app.press(&[keysym::TAB]);
    app.expect("focus moved item=selectButton");
    app.press(&[keysym::RETURN]);
    app.focus("labelsField");
    desk.picture("labels-12-inside");
    app.type_text("norw");
    app.press(&[keysym::RETURN]);
    app.expect("focus moved item=fieldInput");
    desk.picture("labels-13-placed");
    app.press(&[keysym::RETURN]);
    app.expect("toast shown");
    desk.wait_until("it is made", |desk| {
        labels(desk).contains(&("Travel/Norway/oslo".to_owned(), true))
    });
    end(app);
}

/// The smallest window (DESIGN §3.44): the folder list, a label's list and the panel fit.
#[test]
fn labels_have_room_in_a_narrow_window() {
    let Some(desk) = Desk::with_screen((500, 560)) else {
        return;
    };
    let mut app = start(&desk);
    app.press(&[keysym::CONTROL, key(b'b')]);
    app.focus("folderTree");
    desk.picture("labels-narrow-1-folders");
    app.press(&[keysym::ESCAPE]);
    go_to(&mut app, "norway");
    app.expect(&rows(1));
    desk.picture("labels-narrow-2-list");
    end(app);
}
