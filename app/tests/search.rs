//! Searching end to end, on a desk of its own ([`desk`]) with a mailbox on the fake Microsoft Graph:
//! what is typed, the filters and dates, people, the recent searches, what only the server has, and
//! what happens without a network and when an account leaves. All of it with the keyboard.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use desk::{App, Desk, fake, first_sign_in, keysym, open_accounts};
use serde_json::json;
use wiremock::ResponseTemplate;

/// The Inbox: ten messages, five about the budget, of which one is unread; three are from Mara.
fn fill(desk: &Desk) {
    let mut mailbox = desk.graph.mailbox();
    mailbox.fill("f-inbox", 10);
    mailbox.fill("f-archive", 1);
    for (id, message) in &mut mailbox.messages {
        message.read = true;
        message.focused = true;
        let Some(number) = id.strip_prefix("f-inbox-") else {
            continue;
        };
        let number: u32 = number.parse().unwrap();
        message.received = number * 86_400;
        if number < 5 {
            message.subject = format!("Quarterly budget {number}");
        }
        // The oldest: the last of what is found, which no test opens.
        if number == 0 {
            message.read = false;
        }
        if number.is_multiple_of(4) {
            message.properties.insert(
                "from".to_owned(),
                json!({"emailAddress": {"name": "Mara Lindqvist", "address": "mara@example.com"}}),
            );
        }
    }
}

/// The app, signed in, with everything there is in the list.
fn start(desk: &Desk) -> App {
    fill(desk);
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    // Signing in may have seen it already.
    let list = "rows=10 filter=\"all\"";
    if !app.seen.iter().any(|line| line.contains(list)) {
        app.expect(list);
    }
    app
}

fn found(messages: usize) -> String {
    format!("search shown active=true state=\"rows\" messages={messages} ")
}

const NOTHING_FOUND: &str = "search shown active=true state=\"empty\" messages=0 ";
const CLOSED: &str = "search shown active=false";

fn ctrl_e(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b'e')]);
    app.focus("searchBoxField");
}

/// Ctrl+E and the words. The index follows the sync, so the number can come in steps; and what the
/// beginning of the words finds may be shown before. Returns the line that says it is all there.
fn search(app: &mut App, words: &str, messages: usize) -> String {
    ctrl_e(app);
    app.type_text(words);
    let title = format!(
        "title_letters={}",
        format!("Results for “{words}”").chars().count()
    );
    app.expect_all(&[&found(messages), &title])
}

/// From the results to this filter's chip, and Space on it.
fn filter(app: &mut App, right: usize, name: &str) {
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.press(&[keysym::HOME]);
    for _ in 0..right {
        app.press(&[keysym::RIGHT]);
    }
    app.focus(name);
    app.press(&[keysym::SPACE]);
}

/// What was typed and who was found are nobody's business.
fn quit(mut app: App) {
    app.drain();
    for word in ["budget", "Mara", "mara", "sesame"] {
        let told = app.seen.iter().find(|line| line.contains(word));
        assert_eq!(told, None, "the log says {word}");
    }
    app.quit();
}

#[test]
fn mail_is_found_filtered_and_left_again() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");

    // Typed letter by letter, and down into the results: the first is read.
    search(&mut app, "budget", 5);
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.expect("result read there=true");
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=1");
    // Ctrl+. is the next one, as in a folder.
    app.press(&[keysym::CONTROL, u32::from(b'.')]);
    app.expect("result chosen row=2");
    // Enter goes on to the message, and Esc comes back from there.
    app.press(&[keysym::RETURN]);
    app.expect("focus moved item=readingScroller ");
    app.press(&[keysym::ESCAPE]);
    app.focus("resultsControl");

    // On and off again: Unread.
    filter(&mut app, 3, "filter-unread");
    app.expect("search filters shown set=[\"unread\"]");
    app.expect(&found(1));
    app.press(&[keysym::SPACE]);
    app.expect("search filters shown set=[]");
    app.expect(&found(5));

    // From: those who wrote what was found, the most frequent first.
    app.press(&[keysym::HOME]);
    app.focus("filter-from");
    app.press(&[keysym::SPACE]);
    app.expect("filter choices shown count=2");
    app.focus("choice0");
    app.press(&[keysym::DOWN]);
    app.focus("choice1");
    app.press(&[keysym::RETURN]);
    app.expect("search filters shown set=[\"from\"]");
    app.expect(&found(2));
    app.expect_state("focus moved", "item=filter-from ");
    app.press(&[keysym::SPACE]);
    app.expect(&found(5));

    // Esc closes it, and the folder is as it was.
    app.press(&[keysym::ESCAPE]);
    app.expect(CLOSED);
    app.focus("messageList");
    quit(app);
}

#[test]
fn dates_the_order_and_people() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    search(&mut app, "budget", 5);
    app.press(&[keysym::DOWN]);
    app.focus("resultsControl");
    // Nothing came today: the page says so, and the filter is taken off where it was set.
    filter(&mut app, 1, "filter-date");
    app.focus("choice0");
    app.press(&[keysym::RETURN]);
    app.expect("search filters shown set=[\"date\"]");
    app.expect(NOTHING_FOUND);
    app.expect_state("focus moved", "item=filter-date ");
    app.press(&[keysym::SPACE]);
    app.expect(&found(5));
    // Between two dates, both of them the day the month opens with.
    app.press(&[keysym::SPACE]);
    app.focus("choice0");
    for _ in 0..4 {
        app.press(&[keysym::DOWN]);
    }
    app.focus("betweenDates");
    app.press(&[keysym::RETURN]);
    app.expect("search dates opened set=false");
    app.press(&[keysym::RETURN]);
    app.press(&[keysym::RETURN]);
    app.expect("search filters shown set=[\"date\"]");
    app.expect(NOTHING_FOUND);
    app.expect_state("focus moved", "item=filter-date ");
    app.press(&[keysym::SPACE]);
    app.expect(&found(5));

    // The best match first, from the menu.
    app.press(&[keysym::SHIFT, keysym::TAB]);
    app.focus("resultsSort");
    app.press(&[keysym::RETURN]);
    app.focus("sortNewest");
    app.press(&[keysym::DOWN]);
    app.focus("sortBest");
    app.press(&[keysym::RETURN]);
    app.expect("search order chosen best=true");
    app.expect_state("focus moved", "item=resultsSort ");

    // Somebody: the person is above the mail, and Enter there searches for all of theirs.
    app.press(&[keysym::CONTROL, u32::from(b'e')]);
    app.focus("searchBoxField");
    app.type_text("mara");
    app.expect("messages=3 people=1 ");
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.press(&[keysym::RETURN]);
    app.expect("search filters shown set=[\"from\"]");
    app.expect("messages=3 people=0 ");
    quit(app);
}

#[test]
fn searches_are_remembered_and_forgotten() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    for (words, messages) in [("budget", 5), ("mara", 3)] {
        search(&mut app, words, messages);
        app.press(&[keysym::ESCAPE]);
        app.expect(CLOSED);
        app.focus("messageList");
    }
    app.expect("recent searches shown count=2");
    // They are there again after a restart. The newest is first; the one under it searches again.
    app.quit();
    let mut app = desk.app();
    app.expect("recent searches shown count=2");
    app.focus("messageList");
    ctrl_e(&mut app);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect(&found(5));
    app.press(&[keysym::ESCAPE]);
    app.expect(CLOSED);
    app.focus("messageList");
    // One is removed, then all.
    ctrl_e(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect("recent searches shown count=1");
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::RETURN]);
    app.expect("recent searches shown count=0");
    quit(app);
}

#[test]
fn what_only_the_server_has_is_found_and_opened() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    // Two that are not here; one the server finds is.
    let hit = |id: &str, day: u32| {
        json!({
            "id": id, "subject": "Old sesame order", "bodyPreview": "About the order",
            "receivedDateTime": format!("2025-03-{day:02}T09:00:00Z"), "isRead": true,
            "parentFolderId": "f-archive",
            "from": {"emailAddress": {"name": "Mara Lindqvist", "address": "mara@example.com"}},
        })
    };
    let finds = ResponseTemplate::new(200)
        .set_body_json(json!({"value": [hit("old-1", 9), hit("old-2", 8)]}));
    desk.graph.mailbox().serve("GET /messages", finds);
    ctrl_e(&mut app);
    app.type_text("sesame");
    app.expect(NOTHING_FOUND);
    // The page has one button: the server.
    app.press(&[keysym::DOWN]);
    app.focus("emptyPictureAction");
    app.press(&[keysym::RETURN]);
    app.expect(
        "search shown active=true state=\"rows\" messages=2 people=0 on_server=2 server=\"done\"",
    );
    // The first is fetched before it is read.
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.add_message("old-1", "f-archive", 0);
        let message = mailbox.messages.get_mut("old-1").unwrap();
        message.subject = "Old sesame order".to_owned();
    }
    app.press(&[keysym::CONTROL, u32::from(b'e')]);
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.expect("result read there=true");
    // The second is gone there by now: its page says so.
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=1");
    app.expect_all(&["message shown state=\"message\"", "body=\"gone\""]);
    // Without the reading pane its page opens in the place of the results, and says it there. It has come back
    // meanwhile: opening it asks again.
    app.press(&[keysym::CONTROL, keysym::SHIFT, u32::from(b'b')]);
    app.expect("where a message is read beside=false opened=false");
    desk.graph.mailbox().add_message("old-2", "f-archive", 0);
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "where a message is read beside=false opened=true",
        "result read there=true",
        "message shown state=\"message\"",
    ]);
    quit(app);
}

#[test]
fn a_search_without_a_network_a_failing_server_and_an_account_that_leaves() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = start(&desk);
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    let shown = search(&mut app, "budget", 5);
    assert!(shown.contains("server=\"offline\""), "{shown}");
    desk.network(true);
    app.expect("server=\"ready\"");

    // The server cannot: what is here stays, and it can be asked again.
    desk.graph
        .mailbox()
        .serve("GET /messages", fake::error(400, "ErrorInvalidRequest"));
    app.press(&[keysym::DOWN]);
    app.focus("resultsControl");
    app.press(&[keysym::TAB]);
    app.focus("searchServer");
    app.press(&[keysym::RETURN]);
    app.expect("messages=5 people=0 on_server=0 server=\"failed\"");

    // The only account leaves while its mail is shown: the search ends with it.
    app.drain();
    open_accounts(&mut app);
    app.press(&[keysym::DELETE]);
    app.expect_each(&["accounts shown count=0", CLOSED]);
    // Brought back, it can be searched again.
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&["accounts shown count=1", "rows=10 filter=\"all\""]);
    // What had the keyboard before the accounts were opened is a result that is no more.
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    search(&mut app, "budget", 5);
    quit(app);
}
