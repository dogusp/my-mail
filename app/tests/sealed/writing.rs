//! Writing encrypted mail (DESIGN §3.40) with the keys alone: nobody's key and the way out of that, the offer, people who always get it
//! encrypted, a crash, and an end before it was known how a mail is to go.

use std::path::Path;
use std::process::Command;
use std::time::SystemTime;

use my_mail_seal::pgp::{Fingerprint, Message, Pick, PublicKeys, SecretKey, Subkey};
use my_mail_seal::protocol::Locked;
use my_mail_seal::{Seals, Signers};
use my_mail_store::KeyStore;

use super::desk::pointer::Eyes;
use super::desk::{App, Desk, helper, keysym};
use super::{
    PASSPHRASE, found_in, keys_of, message_in, open_draft, start_again, tab_to, with_keys, write,
};

const SEND: [u32; 2] = [keysym::CONTROL, keysym::RETURN];

const fn key(letter: u8) -> u32 {
    letter as u32
}

/// A desk with somebody who listens to what a screen reader gets. None without the helper that works with keys, or without AT-SPI.
fn desk_aloud() -> Option<(Desk, Eyes)> {
    helper()?;
    let mut desk = Desk::new()?;
    let Some(eyes) = Eyes::open(&mut desk) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "at-spi2-core is not installed"
        );
        eprintln!("skipped: at-spi2-core is not installed");
        return None;
    };
    Some((desk, eyes))
}

fn type_address(app: &App, name: &str) {
    app.type_text(name);
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.org");
    app.press(&[keysym::RETURN]);
}

/// A mail to somebody at example.org, for which nothing was said of encryption; the keyboard is in its text.
fn write_plain(app: &mut App, name: &str, subject: &str, text: &str) {
    app.press(&[keysym::CONTROL, key(b'n')]);
    app.expect("writing windows shown windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.focus("toInput");
    type_address(app, name);
    app.drain();
    tab_to(app, "subjectInput");
    app.type_text(subject);
    app.press(&[keysym::TAB]);
    app.focus("bodyArea");
    app.type_text(text);
}

/// The window of the mail that was sent is gone.
fn is_away(app: &mut App) {
    app.expect("writing windows shown windows=0");
    app.keys.as_mut().unwrap().go_back();
}

/// The mails that went out as they were made here, once there are so many.
fn wholes(desk: &Desk, count: usize) -> Vec<String> {
    desk.wait_until("the encrypted mail is sent", |desk| {
        desk.graph.mailbox().wholes("f-sent").len() == count
    });
    desk.graph.mailbox().wholes("f-sent")
}

/// What our own key finds in a mail that was sent. It is opened with the key's backup: the one here has a passphrase that only the keyring knows.
async fn opened(keys: &Path, backup: &Path, helper: &Path, whole: &str) -> String {
    let store = KeyStore::open(keys).await.unwrap();
    let own = store.own_keys().await.unwrap();
    let form = store.own_key(own[0].id).await.unwrap().form;
    store.close().await.unwrap();
    let parts: Vec<Subkey> = form
        .parts
        .iter()
        .map(|part| Subkey {
            name: Fingerprint::V4(part.name.as_bytes().try_into().unwrap()),
            algorithm: part.algorithm,
        })
        .collect();
    let message: Message = message_in(whole);
    let Pick::Ours { key, header } = message.pick(&parts).unwrap() else {
        panic!("it is not for our own key");
    };
    let saved = SecretKey::read(&std::fs::read(backup).unwrap()).unwrap();
    let locked = Locked {
        key: saved[0].packets().to_vec().into(),
        passphrase: PASSPHRASE.to_owned().into(),
    };
    let signers = Signers {
        keys: PublicKeys::read(&form.public).unwrap(),
        readers: Vec::new(),
    };
    let found = Seals::at(helper)
        .open_pgp(
            &message,
            header,
            locked,
            parts[key].name,
            &signers,
            SystemTime::now(),
        )
        .await
        .unwrap();
    // Without the ends of lines that are only there for the way.
    String::from_utf8(found.content)
        .unwrap()
        .replace("=\r\n", "")
}

/// Send sends nothing while somebody couldn't read it, and leads to what can be done. Without encryption it goes only after that was
/// pressed, and Send once more.
#[test]
fn a_mail_to_somebody_without_a_key_waits_for_the_user() {
    const NO_KEY: &str = "my-mail has no key for sam@example.org, so they couldn't read this.";
    let Some((desk, eyes)) = desk_aloud() else {
        return;
    };
    let (mut app, folder) = with_keys(&desk);
    write_plain(&mut app, "sam", "plan", "hello");
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'y')]);
    desk.wait_until("the bar says who has no key", |desk| {
        eyes.sees(desk, NO_KEY)
    });
    desk.picture("writing-no-key");
    app.press(&SEND);
    app.expect_each(&[
        "sending stopped until the encryption is settled",
        "focus moved item=noticeAction ",
    ]);
    // Again: it stops again, and is said again.
    eyes.heard();
    app.press(&SEND);
    app.expect("sending stopped until the encryption is settled");
    eyes.hears(NO_KEY);
    let went = |desk: &Desk| {
        let mailbox = desk.graph.mailbox();
        (mailbox.written("f-sent"), mailbox.wholes("f-sent").len())
    };
    assert_eq!(went(&desk), (Vec::new(), 0));

    app.press(&[keysym::TAB]);
    app.focus("noticeOther");
    app.press(&[keysym::RETURN]);
    app.focus_and_rest("sendButton");
    assert_eq!(went(&desk), (Vec::new(), 0), "that alone sends nothing");
    app.press(&[keysym::RETURN]);
    is_away(&mut app);
    desk.wait_until("it is sent", |desk| went(desk).0.len() == 1);
    let (sent, wholes) = went(&desk);
    assert_eq!(wholes, 0, "not encrypted");
    assert_eq!(sent[0].0, "plan");
    assert!(sent[0].1.contains("hello"));
    app.quit();
    std::fs::remove_dir_all(folder).unwrap();
}

/// Whoever can read encrypted mail is offered it. Marked "Always encrypt", the next mail to them is encrypted by itself.
#[test]
fn the_offer_is_taken_and_kept_for_these_people() {
    const OFFER: &str = "paul@example.org can read encrypted mail.";
    const ONLY: &str = "Only paul@example.org and you can read the text and files.";
    let Some((desk, eyes)) = desk_aloud() else {
        return;
    };
    let (mut app, folder) = with_keys(&desk);
    write_plain(&mut app, "paul", "plan", "wombats-dance");
    desk.wait_until("it is offered", |desk| eyes.sees(desk, OFFER));
    tab_to(&mut app, "noticeAction");
    app.press(&[keysym::RETURN]);
    // The button is gone, and Send is next.
    app.focus("sendButton");
    desk.wait_until("the bar says who can read it", |desk| eyes.sees(desk, ONLY));

    tab_to(&mut app, "encryptMenuButton");
    app.press(&[keysym::RETURN]);
    app.focus("encryptAndSign");
    app.press(&[keysym::END]);
    app.focus("encryptSettings");
    app.press(&[keysym::UP]);
    app.focus("encryptExplained");
    app.press(&[keysym::UP]);
    app.focus("alwaysEncrypt");
    app.press(&[keysym::RETURN]);
    app.focus("encryptMenuButton");
    app.press(&SEND);
    is_away(&mut app);
    let first = wholes(&desk, 1).remove(0);
    assert!(first.contains("multipart/encrypted") && !first.contains("wombats"));

    // Nobody presses Encrypt this time.
    write_plain(&mut app, "paul", "again", "quokkas-dance");
    desk.wait_until("it is encrypted by itself", |desk| eyes.sees(desk, ONLY));
    app.press(&SEND);
    is_away(&mut app);
    for whole in wholes(&desk, 2) {
        assert!(whole.contains("multipart/encrypted") && !whole.contains("quokkas"));
    }
    assert_eq!(desk.graph.mailbox().written("f-drafts"), []);
    app.quit();
    std::fs::remove_dir_all(folder).unwrap();
}

/// What was being written encrypted when my-mail crashed was readable nowhere, is open again, and goes encrypted, with all of it.
#[test]
fn an_encrypted_mail_is_open_again_after_a_crash() {
    const TEXT: &str = "wombats-dance-at-noon";
    let Some(helper) = helper() else {
        return;
    };
    let Some(desk) = Desk::new() else {
        return;
    };
    let (mut app, folder) = with_keys(&desk);
    write(&mut app, "plan", TEXT);
    app.press(&[keysym::CONTROL, key(b's')]);
    app.expect("draft state shown state=\"local\"");
    // Noted after the draft was written: a crash in between leaves it without its window.
    desk.wait_until("the note for a crash has the draft", |desk| {
        let note = std::fs::read(desk.folder.join("state/my-mail/state.json"));
        let note = note.unwrap_or_default();
        serde_json::from_slice::<serde_json::Value>(&note)
            .is_ok_and(|note| note["drafts"].as_array().is_some_and(|all| all.len() == 1))
    });
    app.child.kill().unwrap();
    app.child.wait().unwrap();
    assert_eq!(found_in(&desk.folder, &[TEXT]), []);

    // The X server starts anew when its last client goes: the test's own connection stays meanwhile.
    let old = app;
    let mut app = desk.app();
    drop(old);
    app.expect_each(&[
        "writing windows shown windows=1",
        "draft notes shown recovered=true",
    ]);
    app.keys.as_mut().unwrap().go_to_new_window();
    app.expect_state("focus moved item=", "item=bodyArea ");
    app.type_text("bandicoots");
    app.press(&SEND);
    is_away(&mut app);
    let whole = wholes(&desk, 1).remove(0);
    app.quit();
    assert_eq!(found_in(&desk.folder, &[TEXT]), []);
    assert_eq!(desk.graph.mailbox().written("f-drafts"), []);
    let keys = keys_of(&desk.folder.join("data"));
    let inside = desk
        .runtime
        .block_on(opened(&keys, &folder.join("key.asc"), &helper, &whole));
    assert!(inside.contains(TEXT) && inside.contains("bandicoots"));
    std::fs::remove_dir_all(folder).unwrap();
}

/// Stops the keyring where it is, or lets it go on: meanwhile it answers nothing, as one that hangs.
fn hold_the_keyring(desk: &Desk, is_held: bool) {
    let id = desk.keyring.as_ref().unwrap().id().to_string();
    let signal = if is_held { "STOP" } else { "CONT" };
    let status = Command::new("kill").args(["-s", signal, &id]).status();
    assert!(status.unwrap().success(), "kill -s {signal} failed");
}

/// my-mail ends after Send was pressed and before the keyring said anything, so nobody knows how the mail is to go. It goes nowhere, the
/// next start says so once, and it is sent from there.
#[test]
fn a_mail_nobody_knew_how_to_send_is_told_of_at_the_next_start() {
    const TOLD: &str =
        "wasn't sent: my-mail was closed before it knew whether to encrypt it. It is in Drafts.";
    let Some((desk, eyes)) = desk_aloud() else {
        return;
    };
    let (mut app, folder) = with_keys(&desk);
    write_plain(&mut app, "sam", "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    app.expect("draft state shown state=\"saved\"");
    hold_the_keyring(&desk, true);
    // Somebody new: it is asked anew how this is to go.
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'c')]);
    app.focus("ccInput");
    type_address(&app, "kim");
    app.press(&SEND);
    app.expected_warnings
        .push("a mail is a draft again: it was not known how it is to go");
    app.quit();
    hold_the_keyring(&desk, false);
    assert_eq!(desk.graph.mailbox().written("f-sent"), []);

    let mut app = start_again(&desk);
    eyes.hears(TOLD);
    desk.picture("writing-held-back");
    for pane in 0.. {
        assert!(pane < 12, "F6 never comes to the toast");
        app.press(&[keysym::F6]);
        let moved = app.expect("focus moved item=");
        if moved.contains("item=toastAction ") {
            break;
        }
    }
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.focus("bodyArea");
    app.press(&[keysym::CONTROL, key(b'w')]);
    is_away(&mut app);
    app.quit();

    // It was said, and is not said again.
    let mut app = start_again(&desk);
    eyes.heard();
    open_draft(&mut app);
    app.press(&SEND);
    is_away(&mut app);
    desk.wait_until("it is sent", |desk| {
        desk.graph.mailbox().written("f-sent").len() == 1
    });
    app.drain();
    assert!(
        !app.seen
            .iter()
            .any(|line| line.contains("kind=\"warning\""))
    );
    let sent = desk.graph.mailbox().written("f-sent");
    assert!(sent.len() == 1 && sent[0].0 == "plan" && sent[0].1.contains("hello"));
    assert_eq!(desk.graph.mailbox().written("f-drafts"), []);
    app.quit();
    std::fs::remove_dir_all(folder).unwrap();
}
