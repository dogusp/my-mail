//! Signed and encrypted mail end to end (DESIGN §3.39), with the real helper, on a desk of its own ([`desk`]) and with the
//! keyboard only: a key is made in Settings, what is encrypted for it opens in the reading pane, and nothing that came out of it is
//! readable on the disk or in the log.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;
#[path = "sealed/writing.rs"]
mod writing;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use my_mail_seal::protocol::Locked;
use my_mail_seal::{
    OwnPgp, Seals,
    pgp::{Message, PublicKeys},
};
use my_mail_store::KeyStore;
use serde_json::json;
use wiremock::ResponseTemplate;

use desk::{App, Desk, first_sign_in, keysym};

const PASSPHRASE: &str = "marble-otter-canyon-violin";
/// What only the reader may see: in the text, and in the name and the content of a file.
const INSIDE: [&str; 3] = [
    "Quokkas dance at noon",
    "wombatlist.txt",
    "Bandicoots first",
];
/// The subject inside. The list has it once the message was opened, as it has every other; the log never.
const SUBJECT: &str = "Marsupial timetable";
const MATEO: &str = "someone@example.com";

/// Every file below this folder that has one of these in it, as text or in the way databases and mail write it.
fn found_in(folder: &Path, words: &[&str]) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let content = std::fs::read(&path).unwrap_or_default();
                for word in words {
                    let wide: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
                    let has = |bytes: &[u8]| {
                        content
                            .windows(bytes.len())
                            .any(|part| part.eq_ignore_ascii_case(bytes))
                    };
                    if has(word.as_bytes()) || has(&wide) {
                        found.push((path.clone(), (*word).to_owned()));
                    }
                }
            }
        }
    }
    found
}

/// The folder the keys are kept in, in a folder of their own.
fn keys_of(folder: &Path) -> PathBuf {
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if entry.path().ends_with("keys/keys.db") {
                return folder.parent().unwrap().to_owned();
            }
            if entry.path().is_dir() {
                folders.push(entry.path());
            }
        }
    }
    panic!("no keys were written")
}

/// A message to the key that the app made, signed by a key it has never seen, as a mail program sends it.
async fn sealed(keys: &Path, helper: &Path) -> String {
    let store = KeyStore::open(keys).await.unwrap();
    let own = store.own_keys().await.unwrap();
    let form = store.own_key(own[0].id).await.unwrap().form;
    let (seals, now) = (Seals::at(helper), SystemTime::now());
    let words = || PASSPHRASE.to_owned().into();
    let until = now + Duration::from_hours(365 * 24);
    let mateo = seals
        .make_pgp("Mateo", MATEO, &words(), until, now)
        .await
        .unwrap();
    let locked = || Locked {
        key: mateo.secret.packets().to_vec().into(),
        passphrase: words(),
    };
    let [text, name, file] = INSIDE;
    let content = format!(
        "Content-Type: multipart/mixed; boundary=in; protected-headers=v1\r\nSubject: {SUBJECT}\r\n\r\n\
         --in\r\nContent-Type: text/plain\r\n\r\n{text}\r\n\
         --in\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename={name}\r\n\r\n{file}\r\n--in--\r\n"
    );
    let me = PublicKeys::read(&form.public).unwrap();
    let back = OwnPgp {
        own: locked(),
        parts: mateo.key.subkeys.clone(),
    };
    let readers = PublicKeys::together([&mateo.public, &me]);
    let data = seals.seal_pgp(content.as_bytes(), Some(locked()), &readers, back, now);
    let data = String::from_utf8(data.await.unwrap()).unwrap();
    format!(
        "From: Someone <{MATEO}>\r\nTo: me@example.com\r\nSubject: ...\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=out\r\n\r\n\
         --out\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
         --out\r\nContent-Type: application/octet-stream; name=encrypted.asc\r\n\r\n{data}\r\n--out--\r\n"
    )
}

/// The message, as Exchange gives one it can't look into: an empty text and two files.
fn arrives(desk: &Desk, whole: &str) {
    let mut mailbox = desk.graph.mailbox();
    mailbox.add_message("sealed", "f-inbox", 1_000_000);
    let message = mailbox.messages.get_mut("sealed").unwrap();
    message.read = true;
    message
        .properties
        .insert("subject".to_owned(), json!("..."));
    message.properties.insert(
        "body".to_owned(),
        json!({"contentType": "text", "content": ""}),
    );
    message
        .properties
        .insert("hasAttachments".to_owned(), json!(true));
    let file = |id: &str, media_type: &str, name: &str| {
        json!({
            "@odata.type": "#microsoft.graph.fileAttachment", "id": id, "name": name,
            "contentType": media_type, "size": 900, "isInline": false, "contentId": null,
        })
    };
    let files = json!({"value": [
        file("version", "application/pgp-encrypted", "version.txt"),
        file("data", "application/octet-stream", "encrypted.asc"),
    ]});
    let answer = ResponseTemplate::new(200).set_body_json(files);
    mailbox.serve("GET /messages/sealed/attachments", answer);
    let raw = ResponseTemplate::new(200).set_body_raw(whole.as_bytes().to_vec(), "text/plain");
    mailbox.serve("GET /messages/sealed/$value", raw);
}

fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        let moved = app.expect("focus moved item=");
        if moved.contains(&format!("item={item} ")) {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}

/// Makes a key in Settings and saves its backup.
fn make_key(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..6 {
        app.press(&[keysym::DOWN]);
    }
    app.expect("settings section shown section=\"Encryption\"");
    tab_to(app, "encryptionAct");
    app.press(&[keysym::RETURN]);
    app.focus("keyContinue");
    app.press(&[keysym::RETURN]);
    app.focus("keyWays");
    app.press(&[keysym::RETURN]);
    for _ in 0..2 {
        app.focus("fieldInput");
        app.type_text(PASSPHRASE);
        app.press(&[keysym::RETURN]);
    }
    app.focus("keyDone");
    app.press(&[keysym::RETURN]);
    app.focus("encryptionAct");
}

#[test]
fn an_encrypted_message_opens_and_leaves_nothing_readable_behind() {
    let Some(helper) = desk::helper() else {
        return;
    };
    let Some(desk) = Desk::new() else {
        return;
    };
    let folder = desk::new_folder();
    std::fs::create_dir_all(&folder).unwrap();
    desk.choices.lock().unwrap().push(folder.join("key.asc"));
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    make_key(&mut app);
    app.quit();

    let data = desk.folder.join("data");
    let whole = desk.runtime.block_on(sealed(&keys_of(&data), &helper));
    arrives(&desk, &whole);
    let mut app = desk.app();
    app.expect("screen shown screen=\"accounts\"");
    app.focus("messageList");
    app.press(&[keysym::HOME]);
    app.expect_all(&["message shown", "body=\"text\"", "marks=\"lock"]);
    app.drain();
    for word in INSIDE.iter().chain([&SUBJECT, &PASSPHRASE]) {
        assert!(!app.seen.iter().any(|line| line.contains(word)), "{word}");
    }
    // While it is open, and after the end, when the databases are written out in full.
    let nothing: [(PathBuf, String); 0] = [];
    assert_eq!(found_in(&desk.folder, &INSIDE), nothing);
    app.quit();
    assert_eq!(found_in(&desk.folder, &INSIDE), nothing);
    assert_eq!(found_in(&desk.folder, &[PASSPHRASE]), nothing);
    // The subject is found, so the search does see what is readable.
    assert_ne!(
        found_in(&desk.folder, &[SUBJECT]),
        [] as [(std::path::PathBuf, String); 0]
    );
    std::fs::remove_dir_all(folder).unwrap();
}

/// my-mail with an account that has a key of its own, and Paul's; the keyboard is on the messages. The folder has the key's backup, and is
/// for the test to delete.
fn with_keys(desk: &Desk) -> (App, PathBuf) {
    let folder = desk::new_folder();
    std::fs::create_dir_all(&folder).unwrap();
    let pauls = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/paul-key.asc");
    desk.choices
        .lock()
        .unwrap()
        .extend([folder.join("key.asc"), pauls]);
    let mut app = desk.app();
    first_sign_in(desk, &mut app);
    make_key(&mut app);
    tab_to(&mut app, "peopleKeys");
    app.press(&[keysym::RETURN]);
    app.focus("settingsBack");
    tab_to(&mut app, "peopleAdd");
    app.press(&[keysym::RETURN]);
    tab_to(&mut app, "peopleList");
    app.quit();
    (start_again(desk), folder)
}

/// Another start, with an account there.
fn start_again(desk: &Desk) -> App {
    let mut app = desk.app();
    app.expect("screen shown screen=\"accounts\"");
    app.focus("messageList");
    app
}

/// Opens the only draft from the Drafts folder; the keyboard is in its text.
fn open_draft(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b'y')]);
    app.focus("folderField");
    app.type_text("drafts");
    app.press(&[keysym::RETURN]);
    app.expect_each(&[
        "list shown state=\"rows\" rows=1 ",
        "focus moved item=messageList ",
    ]);
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::RETURN]);
    app.expect("writing windows shown windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.focus("bodyArea");
}

/// The `OpenPGP` message in a mail that was sent.
fn message_in(whole: &str) -> Message {
    let start = whole.find("-----BEGIN PGP MESSAGE-----").unwrap();
    let end = whole.find("-----END PGP MESSAGE-----").unwrap();
    let inside = format!("{}-----END PGP MESSAGE-----\r\n", &whole[start..end]);
    Message::read(inside.as_bytes()).unwrap()
}

/// Opens a mail to Paul with this subject, which is encrypted before anything of it is written.
fn write(app: &mut App, subject: &str, text: &str) {
    app.press(&[keysym::CONTROL, u32::from(b'n')]);
    app.expect("writing windows shown");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.focus("toInput");
    app.press(&[keysym::CONTROL, keysym::SHIFT, u32::from(b'y')]);
    app.type_text("paul");
    app.press(&[keysym::SHIFT, u32::from(b'2')]);
    app.type_text("example.org");
    app.press(&[keysym::RETURN]);
    app.drain();
    tab_to(app, "subjectInput");
    app.type_text(subject);
    app.press(&[keysym::TAB]);
    app.focus("bodyArea");
    app.type_text(text);
}

/// What is written encrypted is readable nowhere but in its window: not on the disk, not at the server as a draft, not in the log, and
/// not on its way.
#[test]
fn a_mail_that_is_written_encrypted_is_readable_nowhere_else() {
    const TEXT: &str = "wombats-dance-at-noon";
    const TITLE: &str = "quokkatimetable";
    if desk::helper().is_none() {
        return;
    }
    let Some(desk) = Desk::new() else {
        return;
    };
    let (mut app, folder) = with_keys(&desk);
    write(&mut app, TITLE, TEXT);
    desk.picture("writing-encrypted");
    app.press(&[keysym::CONTROL, u32::from(b's')]);
    app.expect("draft state shown state=\"local\"");
    let nothing: [(PathBuf, String); 0] = [];
    assert_eq!(found_in(&desk.folder, &[TEXT]), nothing);
    app.keys.as_mut().unwrap().go_back();
    app.quit();
    // All of the databases is written out by now.
    assert_eq!(found_in(&desk.folder, &[TEXT]), nothing);
    // At the server it is encrypted too, with its subject.
    let kept = desk.graph.mailbox().wholes("f-drafts");
    assert_eq!(kept.len(), 1);
    assert!(kept[0].contains("multipart/encrypted"));
    assert!(!kept[0].contains(TEXT) && !kept[0].contains(TITLE));

    // It opens again, whole, and goes.
    let mut app = start_again(&desk);
    open_draft(&mut app);
    app.press(&[keysym::CONTROL, keysym::RETURN]);
    app.expect("writing windows shown windows=0");
    app.keys.as_mut().unwrap().go_back();
    desk.wait_until("it is sent", |desk| {
        desk.graph.mailbox().wholes("f-sent").len() == 1
    });
    app.drain();
    for word in [TEXT, TITLE, PASSPHRASE] {
        assert!(!app.seen.iter().any(|line| line.contains(word)), "{word}");
    }
    app.quit();
    assert_eq!(found_in(&desk.folder, &[TEXT, PASSPHRASE]), nothing);
    // The search does see what is readable: the subject is in the list, as every other.
    assert_ne!(
        found_in(&desk.folder, &[TITLE]),
        [] as [(std::path::PathBuf, String); 0]
    );

    let whole = desk.graph.mailbox().wholes("f-sent").remove(0);
    assert!(!whole.contains(TEXT) && !whole.contains(TITLE));
    assert!(whole.contains("multipart/encrypted") && whole.contains("paul@example.org"));
    // Paul's key opens it, and ours.
    let message = message_in(&whole);
    assert_eq!(message.readers(), 2);
    assert_eq!(desk.graph.mailbox().written("f-drafts"), []);
    std::fs::remove_dir_all(folder).unwrap();
}
