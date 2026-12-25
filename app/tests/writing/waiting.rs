//! Send, closing and quitting while a file is still being copied, which takes as long as the test wants.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::time::Duration;

use super::desk::{App, Desk, keysym};
use super::{
    back_tab, end, go_back, go_to_new_window, holds, key, sends, server, settle, start,
    start_aloud, write,
};

const SEND: [u32; 2] = [keysym::CONTROL, keysym::RETURN];

/// Nobody else can open this file: whoever does waits until what this gives is dropped, as on a network drive that
/// does not answer. (A lease, `fcntl(2)`: the kernel takes it back after 45 s.)
#[allow(unsafe_code)]
fn hold_up(path: &PathBuf) -> File {
    let file = File::options().read(true).write(true).open(path).unwrap();
    // SAFETY: plain calls without pointers. The signal says that somebody waits; it would end the test.
    let taken = unsafe {
        libc::signal(libc::SIGIO, libc::SIG_IGN);
        libc::fcntl(file.as_raw_fd(), libc::F_SETLEASE, libc::F_WRLCK)
    };
    assert_eq!(taken, 0, "{}", std::io::Error::last_os_error());
    file
}

/// A mail with a file that is being copied and does not get on.
pub(super) fn write_with_slow_file(desk: &Desk, app: &mut App) -> File {
    write(app, "plan", "hello");
    let path = desk.folder.join("home").join("photos.zip");
    std::fs::write(&path, b"every byte").unwrap();
    let slow = hold_up(&path);
    desk.choices.lock().unwrap().push(path);
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'a')]);
    app.expect("draft files shown states=[\"uploading\"]");
    slow
}

#[test]
fn what_is_written_while_send_waits_goes_along() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let slow = write_with_slow_file(&desk, &mut app);
    app.press(&SEND);
    app.expect("draft state shown state=\"waiting\"");
    app.type_text("more");
    // Long enough for it to be saved in between.
    std::thread::sleep(Duration::from_secs(3));
    // Another person, who is not finished when the mail can go, and the end of the text.
    while !back_tab(&mut app).contains("item=subjectInput ") {}
    app.type_text("x");
    while !back_tab(&mut app).contains("item=toInput ") {}
    app.type_text("kim");
    app.press(&[keysym::SHIFT, key(b'2')]);
    app.type_text("example.com");
    std::thread::sleep(Duration::from_secs(3));
    app.drain();
    assert_eq!(sends(&desk), 0);
    assert!(!app.seen.iter().any(|line| line.contains("windows=0")));
    drop(slow);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    desk.wait_until("it is sent", |desk| server(desk, "f-sent").len() == 1);
    let mailbox = desk.graph.mailbox();
    let mut messages = mailbox.messages.values();
    let sent = messages.find(|own| own.folder == "f-sent").unwrap();
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].bytes, b"every byte");
    let to = &sent.properties["toRecipients"];
    assert_eq!(to[1]["emailAddress"]["address"], "kim@example.com");
    drop(mailbox);
    let (subject, text) = server(&desk, "f-sent").remove(0);
    assert!(subject.contains('x') && text.contains("hellomore"));
    assert_eq!(sends(&desk), 1);
    end(app);
}

#[test]
fn closing_waits_for_the_file_and_keeps_both() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let slow = write_with_slow_file(&desk, &mut app);
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("draft state shown state=\"waiting\"");
    app.type_text("more");
    settle(&mut app);
    drop(slow);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    holds(&desk, "f-drafts", "plan", "hellomore");
    desk.wait_until("its file is there", |desk| {
        desk.graph.mailbox().files_in("f-drafts") == ["photos.zip"]
    });
    end(app);
}

#[test]
fn a_mail_that_waited_for_its_file_when_my_mail_ended_needs_the_user() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let slow = write_with_slow_file(&desk, &mut app);
    app.press(&SEND);
    app.expect("draft state shown state=\"waiting\"");
    let asked = std::time::Instant::now();
    app.quit();
    assert!(
        asked.elapsed() < Duration::from_secs(20),
        "it does not wait for the drive"
    );
    drop(slow);
    let mut app = desk.app();
    app.expect_state("outbox shown", "rows=1 states=[\"failed\"]");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(sends(&desk), 0);
    end(app);
}

/// Ends my-mail as a crash does, once the note of what is open has the draft. The note is written after the
/// draft: a kill in between leaves the draft without its window.
pub(super) fn crash(desk: &Desk, app: &mut App) {
    desk.wait_until("the note for a crash has the draft", |desk| {
        std::fs::read_to_string(note(desk)).is_ok_and(|text| drafts_of(&text) == [1])
    });
    app.child.kill().unwrap();
    app.child.wait().unwrap();
}

/// What my-mail notes of a run, for after a crash.
fn note(desk: &Desk) -> PathBuf {
    desk.folder.join("state/my-mail/state.json")
}

fn drafts_of(note: &str) -> Vec<i64> {
    let note: serde_json::Value = serde_json::from_str(note).unwrap();
    serde_json::from_value(note["drafts"].clone()).unwrap()
}

#[test]
fn a_file_cut_off_by_a_crash_is_shown_so() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    let slow = write_with_slow_file(&desk, &mut app);
    crash(&desk, &mut app);
    drop(slow);
    // The X server starts anew when its last client goes: the test's own connection stays meanwhile.
    let old = app;
    let mut app = desk.app();
    drop(old);
    app.expected_warnings
        .push("a file of a draft is not uploaded");
    app.expect_each(&[
        "draft notes shown recovered=true",
        "draft files shown states=[\"failed\"]",
    ]);
    end(app);
}

/// A crash in the moment between writing a draft down and noting that it is open: no window comes back, and
/// what was written is in Drafts.
#[test]
fn a_draft_whose_window_was_not_noted_before_a_crash_is_in_drafts() {
    let Some((desk, mut app)) = start() else {
        return;
    };
    // Without a network it is on this computer alone.
    desk.network(false);
    write(&mut app, "plan", "hello");
    app.press(&[keysym::CONTROL, key(b's')]);
    app.expect("draft state shown state=\"local\"");
    crash(&desk, &mut app);
    assert_eq!(server(&desk, "f-drafts"), []);
    let path = note(&desk);
    let mut text: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    text["drafts"] = serde_json::json!([]);
    std::fs::write(&path, text.to_string()).unwrap();
    desk.network(true);
    let old = app;
    let mut app = desk.app();
    drop(old);
    holds(&desk, "f-drafts", "plan", "hello");
    settle(&mut app);
    assert!(
        !app.seen
            .iter()
            .any(|line| line.contains("writing windows shown"))
    );
    end(app);
}

/// The copy ends with the draft that is thrown away. Undo brings back what was written, and the file says that it
/// has to be attached again.
#[test]
fn a_draft_discarded_while_a_file_is_copied_comes_back_without_it() {
    let Some((desk, eyes, mut app)) = start_aloud() else {
        return;
    };
    let slow = write_with_slow_file(&desk, &mut app);
    app.press(&[keysym::CONTROL, keysym::SHIFT, key(b'd')]);
    app.expect("writing windows shown windows=0");
    go_back(&mut app);
    eyes.hears("announced: Draft discarded");
    app.expected_warnings
        .push("a file of a draft is not uploaded");
    app.press(&[keysym::CONTROL, keysym::Z]);
    app.expect_each(&[
        "writing windows shown windows=1",
        "draft files shown states=[\"failed\"]",
    ]);
    go_to_new_window(&mut app);
    eyes.hears("announced: photos.zip: This wasn't copied completely. Attach it again.");
    drop(slow);
    holds(&desk, "f-drafts", "plan", "hello");
    // It does not go without the file unasked.
    app.press(&SEND);
    app.expect("sending stopped");
    assert_eq!(sends(&desk), 0);
    end(app);
}
