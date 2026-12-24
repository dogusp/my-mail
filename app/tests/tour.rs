//! The one test that runs the whole app on every system: it is started, signs in through the system's own browser,
//! shows the Inbox, opens a formatted message, and is closed. What it shows is asked the way a screen reader asks, and
//! a picture of each step is kept. Microsoft is the tests' stand-in, and the mail is made up.
//!
//! - **Linux**: on a desk of its own (`desk`), as every other end-to-end test.
//! - **Windows and macOS** (`tour/machine.rs`): on the real desktop, with the user's own folders and credential store,
//!   because that is what has to be seen to work. So it runs only on a machine that is thrown away afterwards, which
//!   `MY_MAIL_THROWAWAY_MACHINE=yes` says (`.github/workflows/ports.yml`).
//!
//! There it also looks at what only that system has (`tour/windows_own.rs`, `tour/macos_own.rs`): the title bar, the menu bar, the
//! number on the icon, a contrast theme, and the names and roles a screen reader gets. All of it is looked at before the test
//! fails, and `system.txt` beside the pictures has what was found.
//!
//! | Variable | |
//! | --- | --- |
//! | `MY_MAIL_TOUR_PROGRAM` | another program than the one just built: one that is installed. It has to be a test build |
//! | `MY_MAIL_TOUR_FOLDER` | where the pictures and the log go |
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[cfg(target_os = "linux")]
mod desk;
#[cfg(not(target_os = "linux"))]
#[path = "tour/machine.rs"]
mod desk;
#[cfg(target_os = "linux")]
#[path = "tour/linux.rs"]
mod stage;
#[cfg(not(target_os = "linux"))]
use desk as stage;

use std::time::{Duration, Instant};

use desk::fake::State;
use desk::{Log, shown};
use serde_json::json;
use stage::Stage;

const SUBJECT: &str = "Winter programme";
/// Only in the message itself, not in the list.
const WORDS: &str = "Everybody is welcome in the garden";

/// What the desktop gives a user: eyes and a hand.
trait Desktop {
    /// What the app says of itself.
    fn log(&mut self) -> &mut Log;
    /// The name of everything that shows.
    fn names(&self) -> Vec<String>;
    /// Presses what has this name, or has it in its name, and waits for it to show first.
    fn press(&self, name: &str);
    /// Takes a picture of the screen.
    fn picture(&self, name: &str);
    /// Looks at what only this system has, and says what is not as it should be. `row` is a message in the list.
    fn look_at_the_system(&self, row: &str) -> Vec<String>;
    /// Has the app end, as a user does.
    fn leave(&self);

    /// Waits until something shows with these words in its name.
    fn sees(&self, words: &str) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let names = self.names();
            if names.iter().any(|name| name.contains(words)) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{words:?} is not among {names:#?}"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// One formatted message above three plain ones.
fn fill(mailbox: &mut State) {
    mailbox.fill("f-inbox", 3);
    mailbox.add_message("programme", "f-inbox", 1_000_000);
    let message = mailbox.messages.get_mut("programme").unwrap();
    SUBJECT.clone_into(&mut message.subject);
    let html = format!(
        "<h1 style=\"color: #a33\">{SUBJECT}</h1><p>{WORDS}.</p>\
         <table border=\"1\"><tr><td>Monday</td><td>Soup</td></tr></table>"
    );
    message.properties.insert(
        "body".to_owned(),
        json!({"contentType": "html", "content": html}),
    );
}

#[test]
fn signs_in_reads_a_message_and_closes() {
    let Some(mut stage) = Stage::set(fill) else {
        return;
    };
    let log = stage.log();
    log.expect("screen shown screen=\"first-start\"");
    stage.sees("Microsoft");
    stage.picture("1-first-start");

    stage.press("Microsoft");
    stage.log().expect_each(&[
        "accounts shown count=1",
        "screen shown screen=\"accounts\"",
        &shown("signed-in"),
        "sign-in finished with_account=true",
        "list shown state=\"rows\" rows=4",
    ]);
    stage.sees(SUBJECT);
    stage.picture("2-inbox");

    stage.press(SUBJECT);
    let log = stage.log();
    log.expect_all(&["message shown", "body=\"html\""]);
    stage.sees(WORDS);
    stage.picture("3-message");

    let faults = stage.look_at_the_system(SUBJECT);
    stage.leave();
    stage.log().expect("closed cleanly");
    stage.ends();
    assert!(faults.is_empty(), "{faults:#?}");
}
