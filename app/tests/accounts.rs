//! The accounts screens end to end, on a desk of their own ([`desk`]).

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use std::net::TcpStream;
use std::sync::atomic::Ordering;

use url::Url;

use desk::{
    Answer, App, Desk, PEOPLE, Visit, choose_microsoft, first_sign_in, follow, keysym,
    open_accounts, shown,
};

const BACKSPACE: u32 = 0xff08;

#[test]
fn signing_in_from_first_start_and_adding_the_same_account_again() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_accounts(&mut app);
    assert_eq!(desk.token(0).as_deref(), Some("FAKE-REFRESH-TOKEN-1"));
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    let opened = desk.opened();
    assert_eq!(opened.len(), 1);
    let (window, page) = &opened[0];
    if desk.is_wayland() {
        // Qt gives no handle of a Wayland window: the browser comes without a parent.
        assert_eq!(window, "");
    } else {
        let id = window.strip_prefix("x11:").unwrap_or_else(|| {
            panic!("the browser's parent is the app's X11 window, not {window:?}")
        });
        assert_ne!(u32::from_str_radix(id, 16).unwrap(), 0);
    }
    assert!(page.starts_with(&desk.graph.server().uri()), "{page}");

    // Settings → Accounts is open with the new account current: Tab passes its More button to
    // Add an account, and the same person signs in again.
    app.press(&[keysym::TAB]);
    app.press(&[keysym::TAB]);
    app.focus("addAccount");
    app.press(&[keysym::RETURN]);
    choose_microsoft(&mut app);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect(&shown("already-here"));
    app.focus("primaryAction");
    app.press(&[keysym::RETURN]);
    app.expect("sign-in finished with_account=true");
    assert_eq!(desk.opened().len(), 2);
    assert_eq!(desk.rows().len(), 1, "nothing was added");
    assert_eq!(
        desk.token(0).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2"),
        "the same person's new sign-in renews the stored one"
    );
    app.quit();
}

#[test]
fn cancelling_a_sign_in_closes_the_listener() {
    let Some(desk) = Desk::new() else {
        return;
    };
    desk.visits.lock().unwrap().push(Visit::Stay);
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    choose_microsoft(&mut app);
    // Cancel takes the focus while the page opens.
    app.expect_each(&[
        "sign-in shown state=\"waiting\" link_ready=true",
        "focus moved item=secondaryAction ",
    ]);
    desk.wait_until("the browser is asked", |desk| !desk.opened().is_empty());
    let page = Url::parse(&desk.opened()[0].1).unwrap();
    let redirect: Url = page
        .query_pairs()
        .find(|(name, _)| name == "redirect_uri")
        .map(|(_, value)| value.parse().unwrap())
        .unwrap();
    let listener = format!(
        "{}:{}",
        redirect.host_str().unwrap(),
        redirect.port().unwrap()
    );
    assert!(TcpStream::connect(&listener).is_ok(), "the app listens");
    app.press(&[keysym::RETURN]);
    app.expect(&shown("first-start"));
    desk.wait_until("the listener is closed", |_| {
        TcpStream::connect(&listener).is_err()
    });
    assert_eq!(desk.rows(), []);
    assert!(desk.token(0).is_none());
    app.quit();
}

#[test]
fn a_locked_keyring_waits_for_continue() {
    let Some(desk) = Desk::new() else {
        return;
    };
    desk.lock_keyring();
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    choose_microsoft(&mut app);
    app.expect(&shown("keyring-locked"));
    assert!(
        desk.rows().is_empty(),
        "nothing is kept before the keyring has it"
    );
    // The user unlocks the keyring in the desktop's prompt, then Continue (focused).
    app.focus("primaryAction");
    desk.unlock_keyring();
    app.press(&[keysym::RETURN]);
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    app.quit();
}

#[test]
fn removing_an_account_undo_and_after_the_toast() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_accounts(&mut app);
    // Delete on the current row: hidden at once, Undo offered, nothing deleted yet.
    let mark = app.seen.len();
    app.press(&[keysym::DELETE]);
    app.expect("accounts shown count=0");
    app.expect_all(&["toast shown", "undoable=true"]);
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), true)]);
    assert!(desk.token(0).is_some());
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("toast gone");
    app.expect("accounts shown count=1");
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    // The sign-in is still there: the one of before, or the one Microsoft gave for it when the
    // account's sync, which Undo starts again, asked for an access token.
    let token = desk.token(0);
    assert!(
        matches!(
            token.as_deref(),
            Some("FAKE-REFRESH-TOKEN-1" | "FAKE-REFRESH-TOKEN-2")
        ),
        "{token:?}"
    );
    app.drain();
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains("screen shown screen=\"first-start\"")),
        "first start does not show while the removal can be undone"
    );
    // Esc closes Settings and gives the keyboard back to the list; Ctrl+, opens it again.
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    open_accounts(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect("accounts shown count=0");
    app.expect_all(&["toast shown", "undoable=true"]);
    // The toast's time runs out: the account is deleted and first start shows.
    app.expect("toast gone");
    app.expect("screen shown screen=\"first-start\"");
    desk.wait_until("the keyring entry is deleted", |desk| {
        matches!(desk.try_token(0), Ok(None))
    });
    desk.wait_until("the row is deleted", |desk| desk.rows().is_empty());
    app.quit();
}

/// The keyboard goes from what closes to `item` with nothing between, and stays there when the fade is
/// over: a key pressed meanwhile never reaches what is behind the dialog.
fn goes_straight_to(app: &mut App, item: &str) {
    let moved = app.expect("focus moved item=");
    assert!(moved.contains(&format!("item={item} ")), "first: {moved}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let later = app.drain();
    let later: Vec<&String> = later
        .iter()
        .filter(|line| line.contains("focus moved"))
        .collect();
    assert!(later.is_empty(), "and then: {later:#?}");
}

#[test]
fn removing_an_account_with_a_change_that_waits_asks_first() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    // The sign-in may have read past them.
    for line in [
        "state=\"rows\" rows=3 filter",
        "sync state shown state=\"synced\"",
    ] {
        if !app.seen.iter().any(|seen| seen.contains(line)) {
            app.expect(line);
        }
    }
    let archived = |desk: &Desk| {
        let mailbox = desk.graph.mailbox();
        let mut messages = mailbox.messages.values();
        messages.any(|message| message.folder == "f-archive")
    };
    // Before a message is opened: an answer on its way would say that the network is there.
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[BACKSPACE]);
    app.expect("state=\"rows\" rows=2 filter");
    open_accounts(&mut app);

    // Escape, then Enter on Cancel: the account stays.
    for key in [keysym::ESCAPE, keysym::RETURN] {
        app.press(&[keysym::DELETE]);
        // The archived message, and perhaps one that was read by opening it.
        app.expect("removal asked ");
        app.focus("confirmCancel");
        app.press(&[key]);
        goes_straight_to(&mut app, "accountList");
        assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    }

    // "Remove anyway", then Undo: it is back, and the change still goes to the server.
    app.press(&[keysym::DELETE]);
    app.focus("confirmCancel");
    app.press(&[keysym::TAB]);
    app.focus("confirmAct");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["accounts shown count=0", "undoable=true"]);
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), true)]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect("accounts shown count=1");
    assert!(!archived(&desk), "the server knows nothing of it");
    desk.network(true);
    desk.wait_until("the change reaches the server", archived);

    // Nothing waits any more: no question.
    app.expect("sync state shown state=\"synced\"");
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    open_accounts(&mut app);
    let mark = app.seen.len();
    app.press(&[keysym::DELETE]);
    app.expect_each(&["accounts shown count=0", "undoable=true"]);
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains("removal asked"))
    );
    app.quit();
}

#[test]
fn the_list_and_its_order_survive_a_restart() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_accounts(&mut app);
    // A second person, from Settings → Accounts.
    desk.person.store(1, Ordering::SeqCst);
    app.press(&[keysym::TAB]);
    app.press(&[keysym::TAB]);
    app.focus("addAccount");
    app.press(&[keysym::RETURN]);
    choose_microsoft(&mut app);
    app.expect_each(&["accounts shown count=2"]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the second account is saved", |desk| {
        desk.token(1).is_some()
    });
    // The new account is the current row; Alt+Up moves it first.
    app.focus("accountList");
    app.press(&[keysym::ALT, keysym::UP]);
    let order = [
        (PEOPLE[1].address.to_owned(), false),
        (PEOPLE[0].address.to_owned(), false),
    ];
    desk.wait_until("the move is saved", |desk| desk.rows() == order);
    app.quit();

    let mut app = desk.app();
    app.expect_each(&["screen shown screen=\"accounts\"", "accounts shown count=2"]);
    assert_eq!(desk.rows(), order);
    assert!(desk.token(0).is_some() && desk.token(1).is_some());
    app.quit();
}

/// The row's menu (Return on the current row) and its first item, Sign in again.
fn sign_in_again_from_the_menu(app: &mut App) {
    app.press(&[keysym::RETURN]);
    app.focus("menuSignInAgain");
    app.press(&[keysym::RETURN]);
}

#[test]
fn signing_in_again_and_a_wrong_account_then_try_again() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_accounts(&mut app);
    assert_eq!(desk.token(0).as_deref(), Some("FAKE-REFRESH-TOKEN-1"));

    // Sign in again: the same person, the stored sign-in is renewed.
    sign_in_again_from_the_menu(&mut app);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the sign-in is renewed", |desk| {
        desk.token(0).as_deref() == Some("FAKE-REFRESH-TOKEN-2")
    });
    app.expect_state("focus moved", "item=accountList ");

    // Again, but someone else signs in on Microsoft's page: state 11, nothing changes.
    desk.person.store(1, Ordering::SeqCst);
    sign_in_again_from_the_menu(&mut app);
    app.expect(&shown("wrong-account"));
    app.focus("primaryAction");
    assert!(desk.token(1).is_none(), "the other person is not added");
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    assert_eq!(
        desk.token(0).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2"),
        "the account's own sign-in is kept"
    );

    // Try again signs the same account in again (not an add).
    desk.person.store(0, Ordering::SeqCst);
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    desk.wait_until("the sign-in is renewed again", |desk| {
        desk.token(0).as_deref() == Some("FAKE-REFRESH-TOKEN-4")
    });
    assert_eq!(desk.rows().len(), 1);
    assert_eq!(desk.opened().len(), 4);
    app.quit();
}

#[test]
fn an_organisation_that_needs_consent_signs_in_with_its_own_registration() {
    const THEIR_CLIENT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
    let Some(desk) = Desk::new() else {
        return;
    };
    desk.answers.lock().unwrap().push(Answer::Consent);
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    choose_microsoft(&mut app);
    app.expect(&shown("needs-consent"));
    app.focus("copyMessage");
    assert!(desk.rows().is_empty(), "nothing was added");
    // Try again, then the two fields of "Your IT team registered its own app?".
    app.press(&[keysym::TAB]);
    app.focus("consentTryAgain");
    app.press(&[keysym::TAB]);
    app.focus("fieldInput");
    app.type_text(THEIR_CLIENT);
    app.press(&[keysym::TAB]);
    app.focus("fieldInput");
    app.type_text("example.org");
    // Enter in a field signs in with these.
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    app.expect("sign-in finished with_account=true");
    let opened = desk.opened();
    assert_eq!(opened.len(), 2);
    let page = Url::parse(&opened[1].1).unwrap();
    assert!(
        page.path()
            .starts_with("/example.org/oauth2/v2.0/authorize"),
        "the organisation's tenant: {page}"
    );
    assert!(
        page.query_pairs()
            .any(|(name, value)| name == "client_id" && value == THEIR_CLIENT),
        "the organisation's own app: {page}"
    );
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
    app.quit();
}

#[test]
fn a_browser_that_cannot_open_offers_the_link_for_another_one() {
    let Some(desk) = Desk::new() else {
        return;
    };
    desk.visits.lock().unwrap().push(Visit::Fail);
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    choose_microsoft(&mut app);
    // State 2: the link is there to copy, "Try the browser again" has the focus.
    app.expect_all(&[&shown("browser-failed"), "link_ready=true"]);
    app.focus("primaryAction");
    // The user pastes the link into another browser and signs in there.
    let page = desk.opened()[0].1.clone();
    desk.runtime.block_on(follow(&page));
    app.expect_each(&["accounts shown count=1", "screen shown screen=\"accounts\""]);
    app.expect(&shown("signed-in"));
    desk.wait_until("the account is saved", |desk| desk.token(0).is_some());
    app.quit();
}

#[test]
fn a_removal_the_keyring_refuses_shows_an_error_and_finishes_at_the_next_start() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_accounts(&mut app);
    app.expected_warnings
        .push("an account's removal could not be finished");
    desk.lock_keyring();
    app.press(&[keysym::DELETE]);
    app.expect_all(&["toast shown", "error=false", "undoable=true"]);
    // The toast's time runs out; deleting the keyring entry fails, and an error toast says so.
    app.expect("toast gone");
    app.expect_each(&[
        "screen shown screen=\"first-start\"",
        "toast shown serial=2 error=true undoable=false",
    ]);
    assert_eq!(
        desk.rows(),
        [(PEOPLE[0].address.to_owned(), true)],
        "the row waits for the next start"
    );
    desk.unlock_keyring();
    assert!(
        desk.token(0).is_some(),
        "the sign-in is still in the keyring"
    );
    app.quit();

    // The next start finishes it.
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    desk.wait_until("the row is deleted", |desk| desk.rows().is_empty());
    desk.wait_until("the keyring entry is deleted", |desk| {
        matches!(desk.try_token(0), Ok(None))
    });
    app.quit();
}

#[test]
fn adding_while_the_last_removal_waits_keeps_the_accounts_until_the_sign_in_ends() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_accounts(&mut app);
    desk.visits.lock().unwrap().push(Visit::Stay);
    app.press(&[keysym::DELETE]);
    // No row is left: the focus is on Add an account, which starts a sign-in over Settings.
    app.expect_each(&[
        "toast shown serial=1 error=false undoable=true",
        "focus moved item=addAccount ",
    ]);
    let mark = app.seen.len();
    app.press(&[keysym::RETURN]);
    choose_microsoft(&mut app);
    app.expect_all(&[&shown("waiting"), "link_ready=true"]);
    // The removal's toast runs out while the sign-in waits for the browser.
    app.expect("toast gone");
    desk.wait_until("the removal is finished", |desk| desk.rows().is_empty());
    app.drain();
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains("screen shown screen=\"first-start\"")),
        "the sign-in's dialog is not left over first start"
    );
    // Esc closes the dialog and cancels the sign-in: now first start shows.
    app.press(&[keysym::ESCAPE]);
    app.expect_each(&[
        "sign-in finished with_account=false",
        "screen shown screen=\"first-start\"",
    ]);
    app.quit();
}
