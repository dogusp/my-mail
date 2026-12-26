//! A reply in the reading pane, above the message it answers: sent from there and taken back to there, to everybody, thrown away and
//! brought back.

use serde_json::json;

use super::desk::keysym;
use super::recipients::addresses;
use super::{end, key, sends, server, start};

const SEND: [u32; 2] = [keysym::CONTROL, keysym::RETURN];
const IN_THE_PANE: &str = "reply in the reading pane shown=true";
const GONE: &str = "reply in the reading pane shown=false";

#[test]
fn a_reply_that_is_taken_back_is_in_the_pane_again() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect(IN_THE_PANE);
    app.focus("bodyArea");
    app.type_text("thanks");
    app.press(&SEND);
    app.expect_each(&[GONE, "undoable=true"]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&[IN_THE_PANE, "focus moved item=bodyArea "]);
    assert_eq!(sends(&desk), 0);

    app.type_text("again");
    app.press(&SEND);
    app.expect(GONE);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let text = &server(&desk, "f-sent")[0].1;
    assert!(text.contains("thanks") && text.contains("again"), "{text}");
    let to = addresses(&desk, "f-sent", "toRecipients");
    assert_eq!(to, ["someone@example.com"]);
    assert_eq!(server(&desk, "f-drafts"), []);
    assert_eq!(sends(&desk), 1);
    end(app);
}

/// Everybody the message went to gets the answer, but for the user.
#[test]
fn a_reply_to_all_goes_to_everybody_else() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    {
        let person = |address: &str| json!({"emailAddress": {"name": "", "address": address}});
        let mut mailbox = desk.graph.mailbox();
        mailbox.add_message("team", "f-inbox", 1_000_000);
        let message = mailbox.messages.get_mut("team").unwrap();
        let to = json!([person("me@example.com"), person("pat@example.com")]);
        let cc = json!([person("lou@example.com")]);
        message.properties.insert("toRecipients".to_owned(), to);
        message.properties.insert("ccRecipients".to_owned(), cc);
    }
    app.press(&[keysym::F9]);
    app.expect("list shown state=\"rows\" rows=4 ");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'r')]);
    app.expect(IN_THE_PANE);
    app.focus("bodyArea");
    app.type_text("agreed");
    app.press(&SEND);
    app.expect(GONE);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let to = addresses(&desk, "f-sent", "toRecipients");
    assert_eq!(to, ["someone@example.com", "pat@example.com"]);
    let cc = addresses(&desk, "f-sent", "ccRecipients");
    assert_eq!(cc, ["lou@example.com"]);
    assert_eq!(sends(&desk), 1);
    end(app);
}

#[test]
fn a_reply_that_is_thrown_away_comes_back_to_the_pane() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect(IN_THE_PANE);
    app.focus("bodyArea");
    app.type_text("thanks");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'd')]);
    app.expect_each(&[GONE, "undoable=true"]);
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&[IN_THE_PANE, "focus moved item=bodyArea "]);
    app.type_text("again");
    app.press(&SEND);
    app.expect(GONE);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let text = &server(&desk, "f-sent")[0].1;
    assert!(text.contains("thanks") && text.contains("again"), "{text}");
    assert_eq!(sends(&desk), 1);
    end(app);
}

/// The search stays open under the reply, and what is typed at once is in it.
#[test]
fn a_reply_to_a_search_result_is_written_and_sent_over_the_results() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b'e')]);
    app.focus("searchBoxField");
    app.type_text("inbox");
    app.expect_state("search shown", "state=\"rows\" messages=3 ");
    app.press(&[keysym::DOWN]);
    app.expect("result chosen row=0");
    app.expect_state("message shown", "messages=1 ");
    let mark = app.seen.len();
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.expect_each(&[IN_THE_PANE, "focus moved item=bodyArea "]);
    app.type_text("thanks");
    std::thread::sleep(std::time::Duration::from_secs(1));
    app.drain();
    assert!(
        !app.seen[mark..]
            .iter()
            .any(|line| line.contains("search shown active=false") || line.contains(GONE)),
        "the search or the reply went away"
    );
    app.press(&SEND);
    app.expect(GONE);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    assert!(server(&desk, "f-sent")[0].1.contains("thanks"));
    assert_eq!(sends(&desk), 1);
    end(app);
}
