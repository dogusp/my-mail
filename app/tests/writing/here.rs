//! A draft that only this computer has: a row of Drafts that says so, until the server has it.

use super::desk::{App, keysym};
use super::{end, go_back, go_to_new_window, holds, key, server, start_aloud, write};

const HERE: &str = "On this computer";

fn close(app: &mut App) {
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect_each(&["writing windows shown windows=0", "toast shown"]);
    go_back(app);
}

fn rows(count: usize) -> String {
    format!("list shown state=\"rows\" rows={count} ")
}

#[test]
fn a_draft_written_offline_is_in_drafts_and_says_where_it_is() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    write(&mut app, "plan", "hello");
    close(&mut app);
    holds(&desk, "f-drafts", "plan", "hello");
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    write(&mut app, "offsite", "lisbon");
    close(&mut app);

    app.press(&[keysym::CONTROL, key(b'y')]);
    app.focus("folderField");
    app.type_text("drafts");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&rows(2), "focus moved item=messageList "]);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    let says = format!("Draft. {HERE}. To: sam@example.com. offsite.");
    desk.wait_until("the row says it", |desk| eyes.sees(desk, &says));

    // Enter writes on it.
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    app.focus("bodyArea");
    app.type_text("more");
    close(&mut app);

    // What is done to messages is not done to it; Delete throws it away, and Undo brings it back.
    app.press(&[0xff08]);
    app.press(&[keysym::DELETE]);
    app.expect_each(&[&rows(1), "undoable=true"]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect(&rows(2));

    // With a message of the server: one toast, and one Undo for both.
    app.press(&[keysym::HOME]);
    app.press(&[keysym::SHIFT, keysym::DOWN]);
    app.expect("messages selected count=2");
    app.press(&[keysym::DELETE]);
    app.expect_each(&[" rows=0 filter", "undoable=true"]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect(&rows(2));
    desk.wait_until("both are there again", |desk| {
        eyes.sees(desk, &says) && eyes.sees(desk, "Draft. To: sam@example.com. plan.")
    });

    // The server gets it: the words go, and it is still the row the keys are on.
    app.press(&[keysym::HOME]);
    std::thread::sleep(std::time::Duration::from_millis(500));
    app.drain();
    desk.network(true);
    desk.wait_until("the server has it", |desk| {
        let drafts = server(desk, "f-drafts");
        drafts.len() == 2
            && drafts
                .iter()
                .any(|(subject, text)| subject == "offsite" && text.contains("more"))
    });
    desk.wait_until("the row does not say it any more", |desk| {
        !eyes.sees(desk, HERE) && eyes.sees(desk, "Draft. To: sam@example.com. offsite.")
    });
    let log = app.drain();
    let moved: Vec<_> = log
        .iter()
        .filter(|line| line.contains("message selected") || line.contains("focus moved"))
        .collect();
    assert!(moved.is_empty(), "{moved:#?}");
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    app.focus("bodyArea");
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    end(app);
}

#[test]
fn a_draft_of_this_computer_is_thrown_away_from_the_results() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    write(&mut app, "offsite", "lisbon");
    close(&mut app);
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.type_text("offsite");
    app.expect_all(&["state=\"rows\" messages=1 ", "title_letters=21"]);
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    let says = format!("Draft. {HERE}. To: sam@example.com. offsite.");
    desk.wait_until("the result says where it is", |desk| eyes.sees(desk, &says));

    // By its key, and back again.
    app.press(&[keysym::DELETE]);
    app.expect_each(&["undoable=true", "state=\"empty\" messages=0 "]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&[
        "state=\"rows\" messages=1 ",
        "focus moved item=resultsControl ",
    ]);

    // The keys are on the results again. From its menu, where Delete is the first line: the others are for messages.
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.press(&[keysym::MENU]);
    app.focus("menu-delete");
    app.press(&[keysym::RETURN]);
    app.expect_each(&["undoable=true", "state=\"empty\" messages=0 "]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&[
        "state=\"rows\" messages=1 ",
        "focus moved item=resultsControl ",
    ]);

    // Chosen while the server gets it: it is a message then, and is read.
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.drain();
    desk.network(true);
    app.expect("result read there=true");
    desk.wait_until("the result does not say it any more", |desk| {
        !eyes.sees(desk, HERE)
    });
    app.press(&[keysym::ESCAPE]);
    app.expect("search shown active=false");
    end(app);
}

/// Thrown away from the list while its window is open: the window goes, one toast says it, and Undo brings the
/// draft back to the list.
#[test]
fn an_open_draft_is_thrown_away_from_the_list_with_its_window() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    desk.network(false);
    app.expect("sync state shown state=\"offline\"");
    write(&mut app, "offsite", "lisbon");
    app.press(&[keysym::CONTROL, key(b's')]);
    app.expect("draft state shown state=\"local\"");
    go_back(&mut app);
    app.press(&[keysym::CONTROL, key(b'y')]);
    app.focus("folderField");
    app.type_text("drafts");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[&rows(1), "focus moved item=messageList "]);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::DELETE]);
    app.expect_each(&[
        "writing windows shown windows=0",
        " rows=0 filter",
        "undoable=true",
    ]);
    eyes.hears("announced: Draft discarded");
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect(&rows(1));
    // The keys went to the filters when the list was empty.
    super::tab_to(&mut app, "messageList");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    desk.wait_until("its text is there", |desk| eyes.sees(desk, "offsite"));
    end(app);
}
