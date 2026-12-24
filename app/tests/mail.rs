//! The main window end to end, on a desk of its own ([`desk`]) with a mailbox on the fake Microsoft
//! Graph: folders and messages come in, the list is walked, filtered and expanded with the
//! keyboard, changes on the server appear, and what goes wrong is said and got over.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::{
    App, Desk, PEOPLE, Visit, choose_microsoft, fake, first_sign_in, keysym, open_accounts, shown,
};

/// The Inbox: more messages than the window keeps at once, the first (oldest) five of them under
/// Other, and one conversation of three with the newest message. All are read but the newest ten.
fn fill(desk: &Desk) {
    let mut mailbox = desk.graph.mailbox();
    mailbox.fill("f-inbox", INBOX);
    mailbox.fill("f-sent", 3);
    mailbox.fill("f-archive", 2);
    for (id, message) in &mut mailbox.messages {
        let Some(number) = id.strip_prefix("f-inbox-") else {
            message.read = true;
            continue;
        };
        let number: u32 = number.parse().unwrap();
        message.read = number < INBOX - 10;
        message.focused = number >= 5;
        // Not seconds between them, so that many days are in the list; all in January, which is
        // what the fake Graph has.
        message.received = number * 2_400;
        if [1, 5, 50].contains(&(INBOX - number)) {
            "c-talk".clone_into(&mut message.conversation);
        }
    }
}

const INBOX: u32 = 900;

/// All but five are in Focused, three of them in one conversation.
const FOCUSED: usize = INBOX as usize - 5 - 2;

fn list(rows: usize) -> String {
    format!("rows={rows} filter=\"all\" focus=\"focused\"")
}

/// Waits for the whole Inbox: its Focused tab, up to date. Signing in may have passed the lines that
/// say so: the list takes the keyboard before or after them.
fn whole_inbox(app: &mut App) {
    app.expect_state("list shown ", &list(FOCUSED));
    app.expect_state("sync state shown ", "state=\"synced\"");
}

#[test]
fn mail_comes_in_and_is_walked_with_the_keyboard() {
    let Some(desk) = Desk::new() else {
        return;
    };
    fill(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    whole_inbox(&mut app);

    // The newest message is a conversation: Right opens it, the next Down goes into it.
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::RIGHT]);
    app.expect(&list(FOCUSED + 3));
    app.press(&[keysym::DOWN]);
    app.expect("message selected row=1");
    app.press(&[keysym::LEFT]);
    app.expect("message selected row=0");
    app.press(&[keysym::LEFT]);
    app.expect(&list(FOCUSED));

    // To the end of the list: its rows are read there.
    app.press(&[keysym::END]);
    app.expect(&format!("message selected row={}", FOCUSED - 1));
    let number = |held: &str, name: &str| -> usize {
        let rest = held.split(name).nth(1).unwrap();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().unwrap()
    };
    // What was asked for before may still be answered first; the end comes after it, or this waits in vain.
    loop {
        let held = app.expect("list rows held");
        if number(&held, "first=") + number(&held, "count=") == FOCUSED {
            break;
        }
    }

    // Something changes on the server; F9 asks for it now. The selected message stays selected,
    // one row further down.
    desk.graph
        .mailbox()
        .add_message("new", "f-inbox", 2_000_000);
    app.press(&[keysym::F9]);
    app.expect_each(&[
        &format!("message selected row={FOCUSED}"),
        &list(FOCUSED + 1),
    ]);
    desk.graph.mailbox().delete("f-inbox-0200");
    app.press(&[keysym::F9]);
    app.expect(&list(FOCUSED));

    // The filter is right before the list in the Tab order: Unread are the newest ten and the
    // new one, without the two of the conversation: opening it marked them as read.
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("filterChips");
    app.press(&[keysym::RIGHT]);
    app.expect("list shown state=\"rows\" rows=9 filter=\"unread\" focus=\"focused\"");
    app.press(&[keysym::LEFT]);
    app.expect(&list(FOCUSED));
    // Ctrl+Tab is the other tab, and back.
    app.press(&[keysym::CONTROL, keysym::TAB]);
    app.expect("list shown state=\"rows\" rows=5 filter=\"all\" focus=\"other\"");
    app.press(&[keysym::CONTROL, keysym::TAB]);
    app.expect(&list(FOCUSED));

    // Another folder, from the folder pane: the one after the Inbox and Drafts is Sent Items.
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "focus moved item=messageList ",
        "list shown state=\"rows\" rows=3 filter=\"all\" focus=\"\"",
    ]);
    // And back.
    app.press(&[keysym::CONTROL, keysym::SHIFT, u32::from(b'i')]);
    app.expect(&list(FOCUSED));
    app.quit();
}

#[test]
fn offline_a_refused_sign_in_a_removal_and_a_restart_lose_nothing() {
    let Some(desk) = Desk::new() else {
        return;
    };
    fill(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    whole_inbox(&mut app);

    // Offline: said, and nothing else changes. What came meanwhile is there after it.
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    desk.graph
        .mailbox()
        .add_message("new", "f-inbox", 2_000_000);
    desk.network(true);
    app.expect_each(&[&list(FOCUSED + 1), "sync state shown state=\"synced\""]);

    // Microsoft refuses the sign-in: the status bar and the bar over the list say so, and the mail
    // stays. Its button signs the same account in again.
    let refusal = fake::error(401, "InvalidAuthenticationToken").insert_header(
        "WWW-Authenticate",
        "Bearer error=\"insufficient_claims\", claims=\"eyJhIjoxfQ==\"",
    );
    desk.graph.mailbox().fail("/mailFolders/delta", 1, refusal);
    app.press(&[keysym::F9]);
    app.expect("sync state shown state=\"needs-sign-in\"");
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("filterChips");
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("signInButton");
    app.press(&[keysym::RETURN]);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect_each(&[
        "sign-in finished with_account=true",
        "sync state shown state=\"synced\"",
    ]);
    assert_eq!(desk.rows(), [(PEOPLE[0].address.to_owned(), false)]);
    let asked = desk.opened();
    let page = url::Url::parse(&asked.last().unwrap().1).unwrap();
    assert!(
        page.query_pairs().any(|(name, _)| name == "claims"),
        "what Microsoft asked for is in the sign-in"
    );

    // The account is removed and brought back: its mail goes from the window and comes back.
    app.drain();
    open_accounts(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect_each(&[
        "accounts shown count=0",
        "list shown state=\"loading\" rows=0",
        "folders shown rows=0",
    ]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&["accounts shown count=1", &list(FOCUSED + 1)]);
    app.press(&[keysym::ESCAPE]);
    app.quit();

    // Started again without a network, everything stored is there at once. Graph answers nothing
    // either: what is shown can only come from this computer.
    desk.network(false);
    desk.graph
        .mailbox()
        .fail("/", u32::MAX, wiremock::ResponseTemplate::new(503));
    let mut app = desk.app();
    app.expect_each(&[
        "screen shown screen=\"accounts\"",
        &list(FOCUSED + 1),
        "sync state shown state=\"offline\"",
        "focus moved item=messageList ",
    ]);
    app.quit();
}

#[test]
fn an_account_added_from_the_palette_opens_its_inbox() {
    let Some(desk) = Desk::new() else {
        return;
    };
    fill(&desk);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    whole_inbox(&mut app);
    // Another folder is open when the second account is added from the palette.
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect("list shown state=\"rows\" rows=3 filter=\"all\" focus=\"\"");
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    desk.person.store(1, std::sync::atomic::Ordering::SeqCst);
    desk.visits.lock().unwrap().push(Visit::Follow);
    app.press(&[keysym::CONTROL, u32::from(b'k')]);
    app.focus("paletteField");
    app.type_text("add");
    app.press(&[keysym::SPACE]);
    app.type_text("an");
    app.press(&[keysym::RETURN]);
    choose_microsoft(&mut app);
    app.expect_each(&[
        "sign-in finished with_account=true",
        "accounts shown count=2",
    ]);
    // Not in Settings: the pane has the new account, and its Inbox is open.
    app.expect(&list(FOCUSED));
    let settings = app
        .seen
        .iter()
        .any(|line| line.contains("item=settingsNavigation"));
    assert!(!settings, "Settings stays closed");
    app.quit();
}
