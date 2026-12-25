//! An invitation by mail from somebody the user always encrypts to, answered with the keys alone (DESIGN §3.40): the answer can't be
//! encrypted, so it goes only after a yes of its own.

use std::collections::BTreeMap;
use std::time::Duration;

use my_mail_store::KeyStore;

use super::common::Parts;
use super::desk::pointer::Eyes;
use super::desk::{Desk, helper, keysym};
use super::{PASSWORD, enter_servers, name_the_folders, servers, tab_to, trust_both};

const PRIYA: &str = "priya@example.com";
const WORDS: &str = "but mails about meetings can't be encrypted.";
/// So long the question agrees to nothing (`Theme.questionRest`), with room to spare: the product asks for this rest.
const REST: Duration = Duration::from_millis(600);

/// The mail, and what the server says of its two parts.
fn invitation() -> (Vec<u8>, Parts) {
    let text = "Come";
    let calendar = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:planning@example.com\r\n\
         DTSTAMP:20260301T080000Z\r\nDTSTART:20350417T130000Z\r\nDTEND:20350417T140000Z\r\n\
         SUMMARY:Planning\r\nORGANIZER;CN=Priya:mailto:{PRIYA}\r\n\
         ATTENDEE;RSVP=TRUE:mailto:ann@fastmail.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    );
    let raw = format!(
        "From: Priya <{PRIYA}>\r\nTo: ann@fastmail.com\r\nSubject: Planning\r\nMessage-ID: <planning@example.com>\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"b\"\r\n\r\n\
         --b\r\nContent-Type: text/plain\r\n\r\n{text}\r\n\
         --b\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\n{calendar}\r\n--b--\r\n"
    );
    let part = |kind: &str, parameters: &str, size: usize| {
        format!("(\"TEXT\" \"{kind}\" {parameters} NIL NIL \"7BIT\" {size} 3 NIL NIL NIL NIL)")
    };
    let structure = format!(
        "({}{} \"ALTERNATIVE\" (\"BOUNDARY\" \"b\") NIL NIL NIL)",
        part("PLAIN", "NIL", text.len()),
        part("CALENDAR", "(\"METHOD\" \"REQUEST\")", calendar.len()),
    );
    let sections = BTreeMap::from([
        ("1".to_owned(), text.as_bytes().to_vec()),
        ("2".to_owned(), calendar.into_bytes()),
    ]);
    let parts = Parts {
        structure,
        sections,
    };
    (raw.into_bytes(), parts)
}

#[test]
fn an_answer_that_would_go_readable_needs_a_yes_of_its_own() {
    if helper().is_none() {
        return;
    }
    let Some(mut desk) = Desk::new() else {
        return;
    };
    let Some(eyes) = Eyes::open(&mut desk) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "at-spi2-core is not installed"
        );
        eprintln!("skipped: at-spi2-core is not installed");
        return;
    };
    let servers = servers(&desk);
    servers.imap.inbox(|inbox| {
        let (raw, parts) = invitation();
        inbox.add(&raw);
        let mail = inbox.mails.last_mut().unwrap();
        mail.parts = Some(parts);
        // The newest, so it stands first.
        mail.received = "02-Mar-2026 10:00:00 +0000".to_owned();
    });
    let mut app = desk.app();
    enter_servers(&mut app, &servers, PASSWORD);
    app.press(&[keysym::RETURN]);
    trust_both(&mut app);
    app.expect("focus moved item=roleFolder0 ");
    name_the_folders(&mut app);
    app.quit();
    // She is marked, as with "Always encrypt to these people".
    let keys = desk.folder.join("data/my-mail");
    desk.runtime.block_on(async {
        let store = KeyStore::open(keys).await.unwrap();
        let priya = PRIYA.parse().unwrap();
        store.always_encrypt(priya, true).await.unwrap();
        store.close().await.unwrap();
    });

    let mut app = desk.app();
    app.expect_each(&[
        "list shown state=\"rows\" rows=4",
        "focus moved item=messageList ",
    ]);
    app.press(&[keysym::HOME]);
    desk.wait_until("the invitation shows", |desk| eyes.sees(desk, "Accept"));
    // Nothing sorts the mail of such an account, so its list has no tabs.
    assert!(eyes.sees(&desk, "Has files"), "the list's filters show");
    assert!(!eyes.sees(&desk, "Focused"));
    app.press(&[keysym::RETURN]);
    // A screen reader runs.
    app.focus("readingAloud");
    tab_to(&mut app, "acceptButton");
    app.press(&[keysym::SPACE]);
    app.focus("confirmCancel");
    desk.wait_until("it is said why", |desk| eyes.sees(desk, WORDS));
    desk.picture("answer-readable");
    // Left without a yes: the answers are there again, with the keyboard.
    app.press(&[keysym::ESCAPE]);
    app.focus_and_rest("acceptButton");
    assert!(servers.sent.lock().unwrap().is_empty());

    app.press(&[keysym::SPACE]);
    app.focus("confirmCancel");
    std::thread::sleep(REST);
    app.press(&[keysym::TAB]);
    app.focus("confirmAct");
    app.press(&[keysym::RETURN]);
    app.expect_all(&["message shown", "answer=\"accepted\""]);
    // The undo time passes first.
    desk.wait_until("the answer is sent", |_| {
        !servers.sent.lock().unwrap().is_empty()
    });
    app.quit();
    let sent = servers.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "once, and nothing before the yes");
    let mail = sent[0].to_lowercase();
    assert!(mail.contains(PRIYA));
    assert!(mail.contains("text/calendar") && mail.contains("method=reply"));
    assert!(!mail.contains("multipart/encrypted"));
    assert_eq!(servers.imap.state().violations, [] as [String; 0]);
}
