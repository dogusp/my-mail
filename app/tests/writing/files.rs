//! Files that go with a mail: chosen, copied, uploaded, refused, taken out, and forwarded.

use std::path::PathBuf;
use std::time::Duration;

use super::desk::fake::{self, FileOn};
use super::desk::{App, Desk, keysym};
use super::{end, go_back, go_to_new_window, key, sends, server, start, tab_to, write};

/// Large enough for an upload session, of three ranges.
const LARGE: usize = 5_000_000;

/// What the log says of a file the server did not take.
const REFUSED: &str = "a file of a draft is not uploaded";

const ATTACH: [u32; 3] = [keysym::CONTROL, keysym::SHIFT, key(b'a')];
const SEND: [u32; 2] = [keysym::CONTROL, keysym::RETURN];

/// One red point.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90wS\xde\0\0\0\x0cIDATx\x9cc\xf8\xcf\xc0\0\0\x03\x01\x01\0\xc9\xfe\x92\xef\0\0\0\0IEND\xaeB`\x82";

/// A file on the user's disk that the file chooser gives next.
pub(super) fn chosen(desk: &Desk, name: &str, bytes: &[u8]) -> PathBuf {
    let path = desk.folder.join("home").join(name);
    std::fs::write(&path, bytes).unwrap();
    desk.choices.lock().unwrap().push(path.clone());
    path
}

/// Bytes that say where they stand, so that a range in the wrong place is seen.
fn numbered(size: usize) -> Vec<u8> {
    let numbers = (0..u32::MAX).flat_map(u32::to_le_bytes);
    numbers.take(size).collect()
}

fn files_are(app: &mut App, states: &str) {
    app.expect(&format!("draft files shown states=[{states}]"));
}

/// Send, which asks first; the keyboard is on what the question offers.
fn is_asked(app: &mut App, ask: &str) {
    app.press(&SEND);
    app.expect_each(&[
        &format!("draft question shown ask=\"{ask}\""),
        "focus moved item=noticeAction ",
    ]);
}

/// The files, with their content, of the only message in this folder.
fn files_of(desk: &Desk, folder: &str) -> Vec<(String, Vec<u8>)> {
    let mailbox = desk.graph.mailbox();
    let mut inside = mailbox
        .messages
        .values()
        .filter(|message| message.folder == folder);
    let message = inside.next().expect("a message is there");
    assert!(inside.next().is_none(), "one message only");
    let files = message.files.iter();
    files
        .map(|file| (file.name.clone(), file.bytes.clone()))
        .collect()
}

/// Sends the mail, and waits until it is in Sent Items.
fn goes(desk: &Desk, app: &mut App) {
    app.press(&SEND);
    app.expect("writing windows shown windows=0");
    go_back(app);
    desk.wait_until("the mail is sent", |desk| server(desk, "f-sent").len() == 1);
    assert_eq!(sends(desk), 1);
}

#[test]
fn a_file_that_is_spoken_of_is_asked_for_and_goes_as_it_was_chosen() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "attached.");
    is_asked(&mut app, "files");
    // "Attach files", which the question offers first.
    let small = chosen(&desk, "plan.txt", b"as it was chosen");
    // A press that comes with the question answers nothing: the product rests for 250 ms.
    std::thread::sleep(Duration::from_millis(400));
    app.press(&[keysym::RETURN]);
    files_are(&mut app, "\"ready\"");
    // What happens on the disk afterwards is not the mail's.
    std::fs::write(&small, b"written later").unwrap();
    desk.graph.mailbox().ranges_take(Duration::from_millis(400));
    let large = chosen(&desk, "photos.zip", &numbered(LARGE));
    app.press(&ATTACH);
    files_are(&mut app, "\"ready\", \"uploading\"");
    files_are(&mut app, "\"ready\", \"ready\"");
    std::fs::remove_file(&large).unwrap();
    goes(&desk, &mut app);
    let files = files_of(&desk, "f-sent");
    assert_eq!(files[0], ("plan.txt".into(), b"as it was chosen".to_vec()));
    assert_eq!(files[1].0, "photos.zip");
    assert!(files[1].1 == numbered(LARGE), "every range in its place");
    assert_eq!(files.len(), 2);
    end(app);
}

#[test]
fn a_file_is_taken_out_before_and_while_it_is_uploaded() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    chosen(&desk, "first.txt", b"first");
    app.press(&ATTACH);
    files_are(&mut app, "\"ready\"");
    desk.wait_until("the first file is on the server", |desk| {
        desk.graph.mailbox().files_in("f-drafts") == ["first.txt"]
    });
    desk.graph.mailbox().ranges_take(Duration::from_secs(4));
    chosen(&desk, "photos.zip", &numbered(LARGE));
    app.press(&ATTACH);
    files_are(&mut app, "\"ready\", \"uploading\"");
    tab_to(&mut app, "fileRemove");
    tab_to(&mut app, "fileRemove");
    app.press(&[keysym::SPACE]);
    // The keyboard goes to the file that is left, and with none to the text.
    app.expect_each(&[
        "draft files shown states=[\"ready\"]",
        "focus moved item=fileRemove ",
    ]);
    // The next file goes by a press of its own: the product rests for 250 ms.
    std::thread::sleep(Duration::from_millis(400));
    app.press(&[keysym::SPACE]);
    app.expect_each(&["draft files shown states=[]", "focus moved item=bodyArea "]);
    desk.wait_until("no file is left on the server", |desk| {
        desk.graph.mailbox().files_in("f-drafts").is_empty()
    });
    goes(&desk, &mut app);
    assert_eq!(files_of(&desk, "f-sent"), []);
    end(app);
}

#[test]
fn an_upload_that_fails_is_tried_again() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.expected_warnings.push(REFUSED);
    write(&mut app, "plan", "hello");
    let refusal = fake::error(403, "ErrorAccessDenied");
    // Another session is tried a few times by itself.
    desk.graph.mailbox().fail("/upload/", 100, refusal);
    chosen(&desk, "photos.zip", &numbered(LARGE));
    app.press(&ATTACH);
    files_are(&mut app, "\"failed\"");
    // It cannot go like this, and what is wrong is said where Send was pressed.
    is_asked(&mut app, "file");
    desk.graph.mailbox().heal();
    tab_to(&mut app, "fileRetry");
    app.press(&[keysym::SPACE]);
    app.expect_each(&[
        "draft files shown states=[\"ready\"]",
        "focus moved item=fileRemove ",
    ]);
    goes(&desk, &mut app);
    let files = files_of(&desk, "f-sent");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].0, "photos.zip");
    assert!(files[0].1 == numbered(LARGE), "every range in its place");
    end(app);
}

#[test]
fn a_file_above_the_limit_never_goes_up() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    app.expected_warnings.push(REFUSED);
    write(&mut app, "plan", "hello");
    // One byte more than Outlook takes; it needs no room on the disk.
    let path = chosen(&desk, "film.mkv", b"");
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_len(150 * 1024 * 1024 + 1).unwrap();
    app.press(&ATTACH);
    files_are(&mut app, "\"refused\"");
    // The account's own limit is lower, and only the server knows it.
    let refusal = fake::error(413, "ErrorMessageSizeExceeded");
    desk.graph
        .mailbox()
        .fail("/createUploadSession", 1, refusal);
    chosen(&desk, "photos.zip", &numbered(LARGE));
    app.press(&ATTACH);
    files_are(&mut app, "\"refused\", \"refused\"");
    is_asked(&mut app, "file");
    assert_eq!(sends(&desk), 0);
    assert_eq!(desk.graph.mailbox().files_in("f-drafts"), [""; 0]);
    end(app);
}

#[test]
fn a_picture_stands_in_the_text() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    write(&mut app, "plan", "hello");
    chosen(&desk, "point.png", PNG);
    // The formatting bar is one stop, and the arrows go along it.
    tab_to(&mut app, "formatBold");
    loop {
        app.press(&[keysym::RIGHT]);
        if app
            .expect("focus moved item=")
            .contains("item=formatPicture ")
        {
            break;
        }
    }
    app.press(&[keysym::SPACE]);
    desk.wait_until("the picture is on the server", |desk| {
        desk.graph.mailbox().files_in("f-drafts").len() == 1
    });
    goes(&desk, &mut app);
    let message = {
        let mailbox = desk.graph.mailbox();
        let mut messages = mailbox.messages.values();
        let found = messages.find(|message| message.folder == "f-sent");
        found.unwrap().clone()
    };
    assert_eq!(message.files.len(), 1);
    let id = message.files[0].content_id.clone().unwrap();
    let html = &server(&desk, "f-sent")[0].1;
    assert!(html.contains(&format!("cid:{id}")), "{html}");
    end(app);
}

#[test]
fn a_mail_is_forwarded_with_its_files() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        let newest = mailbox
            .messages
            .iter()
            .max_by_key(|(_, message)| message.received)
            .map(|(id, _)| id.clone())
            .unwrap();
        for name in ["offer.pdf", "terms.pdf"] {
            let file = FileOn {
                id: String::new(),
                name: name.to_owned(),
                media: "application/pdf".to_owned(),
                content_id: None,
                bytes: format!("content of {name}").into_bytes(),
            };
            mailbox.add_file(&newest, file);
        }
    }
    app.press(&[keysym::CONTROL, key(b'f')]);
    app.expect("writing windows shown windows=1");
    go_to_new_window(&mut app);
    app.expect_each(&[
        "focus moved item=toInput ",
        "draft files shown states=[\"ready\", \"ready\"]",
    ]);
    // Without Enter: what is still in the field counts.
    app.type_text("sam");
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.com");
    goes(&desk, &mut app);
    let mut files = files_of(&desk, "f-sent");
    files.sort();
    assert_eq!(
        files,
        ["offer.pdf", "terms.pdf"]
            .map(|name| (name.to_owned(), format!("content of {name}").into_bytes()))
    );
    end(app);
}
