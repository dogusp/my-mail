//! What the running app says of itself, line by line: the tests wait for what it shows, and read it for what must never be
//! in it.

use std::fs::File;
use std::io::{BufRead as _, BufReader, Read, Write as _};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::microsoft::PEOPLE;

/// Generous: a cold start of a debug build on a busy CI machine.
pub(crate) const PATIENCE: Duration = Duration::from_secs(40);

/// The log of one run.
pub(crate) struct Log {
    lines: Receiver<String>,
    pub(crate) seen: Vec<String>,
    /// Warnings this test causes on purpose (a removal the keyring refused).
    pub(crate) expected_warnings: Vec<&'static str>,
    /// How long a line is waited for.
    pub(crate) patience: Duration,
    /// The process whose log it is, for what became of it.
    process: Option<u32>,
}

impl Log {
    /// Reads it as it comes, and keeps it at the end of `file`.
    pub(crate) fn follow(from: impl Read + Send + 'static, file: PathBuf) -> Self {
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            let mut file = File::options()
                .create(true)
                .append(true)
                .open(file)
                .unwrap();
            for line in BufReader::new(from).lines() {
                let Ok(line) = line else { break };
                let _ = writeln!(file, "{line}");
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            lines,
            seen: Vec::new(),
            expected_warnings: Vec::new(),
            patience: PATIENCE,
            process: None,
        }
    }

    /// Whose log it is.
    pub(crate) fn of(mut self, process: u32) -> Self {
        self.process = Some(process);
        self
    }

    /// Why a line did not come: an application that crashed is another matter than one that is silent.
    fn how_it_waited(&self, ended: RecvTimeoutError) -> String {
        match ended {
            RecvTimeoutError::Timeout => "never logged".to_owned(),
            RecvTimeoutError::Disconnected => {
                format!(
                    "ended ({}) and never logged",
                    self.process
                        .map_or_else(|| "unknown how".to_owned(), how_it_ended)
                )
            }
        }
    }

    /// Waits for the next log line that contains every one of `needles`, after the lines already
    /// matched.
    pub(crate) fn expect_all(&mut self, needles: &[&str]) -> String {
        let deadline = Instant::now() + self.patience;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    self.seen.push(line.clone());
                    if needles.iter().all(|needle| line.contains(needle)) {
                        return line;
                    }
                }
                Err(ended) => panic!(
                    "the app {} {needles:?}; its log:\n{}",
                    self.how_it_waited(ended),
                    self.seen.join("\n")
                ),
            }
        }
    }

    pub(crate) fn expect(&mut self, needle: &str) -> String {
        self.expect_all(&[needle])
    }

    /// Waits until the last line with `about` also has `state`: for what is so already, or comes to be,
    /// when another wait may have passed the line that said it.
    pub(crate) fn expect_state(&mut self, about: &str, state: &str) {
        let is = |lines: &[String]| {
            let last = lines.iter().rfind(|line| line.contains(about));
            last.is_some_and(|line| line.contains(state))
        };
        let deadline = Instant::now() + self.patience;
        while !is(&self.seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => self.seen.push(line),
                Err(ended) => panic!(
                    "the app {} {state:?} of {about:?}; its log:\n{}",
                    self.how_it_waited(ended),
                    self.seen.join("\n")
                ),
            }
        }
    }

    /// Waits until each of `needles` was logged, in any order, after the lines already matched:
    /// for lines that different bridge objects write about the same event.
    pub(crate) fn expect_each(&mut self, needles: &[&str]) {
        let mut missing: Vec<&str> = needles.to_vec();
        let deadline = Instant::now() + self.patience;
        while !missing.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(line) => {
                    missing.retain(|needle| !line.contains(needle));
                    self.seen.push(line);
                }
                Err(ended) => panic!(
                    "the app {} {missing:?}; its log:\n{}",
                    self.how_it_waited(ended),
                    self.seen.join("\n")
                ),
            }
        }
    }

    /// Waits until the keyboard focus is on the item named `item` (the window reports each move,
    /// `Session.focusMoved`).
    pub(crate) fn focus(&mut self, item: &str) {
        self.expect(&format!("focus moved item={item} "));
    }

    /// As [`Self::focus`], for a button that sends, deletes, answers or confirms and that my-mail itself gave the keyboard to: for a
    /// quarter of a second (`KeyHold.gap`) it takes no press, as that was meant for what was there before. A test that presses it waits as
    /// long, with room to spare.
    pub(crate) fn focus_and_rest(&mut self, item: &str) {
        self.focus(item);
        std::thread::sleep(std::time::Duration::from_millis(400));
    }

    /// Lines logged so far without being waited for.
    pub(crate) fn drain(&mut self) -> Vec<String> {
        let mut new = Vec::new();
        while let Ok(line) = self.lines.try_recv() {
            self.seen.push(line.clone());
            new.push(line);
        }
        new
    }

    /// Nothing secret or personal reached the log: no token, no authorisation code, no ID token
    /// (a JWT's header starts `eyJ`), no person's name or address (`MY_MAIL_DEBUG` is on: debug
    /// lines included).
    pub(crate) fn assert_log_keeps_secrets(&mut self) {
        self.drain();
        let mut never = vec![
            "FAKE-REFRESH-TOKEN",
            "FAKE-ACCESS-TOKEN",
            "fake-code",
            "eyJ",
        ];
        for person in &PEOPLE {
            never.extend([person.name, person.address]);
        }
        // What the fake mailbox's messages and folders hold.
        never.extend(["Subject ", "Preview ", "Body of ", "Someone", "Sent Items"]);
        let leaks: Vec<(&str, &String)> = self
            .seen
            .iter()
            .flat_map(|line| {
                never
                    .iter()
                    .filter(|secret| line.contains(*secret))
                    .map(move |secret| (*secret, line))
            })
            .collect();
        assert!(leaks.is_empty(), "the log leaks: {leaks:#?}");
    }

    /// No warning or error was logged, by the app or by Qt, but the test platform's own, and what Chromium's
    /// page process says now and then on a busy computer when it is sent something for a page that has just
    /// made way for the next one. Nothing is missing on the screen then.
    pub(crate) fn assert_no_problems(&mut self) {
        self.drain();
        let problems: Vec<&String> = self
            .seen
            .iter()
            .filter(|line| {
                (line.contains(" WARN ") || line.contains("ERROR") || line.contains("qml:"))
                    && !line.contains("signing in against a test identity platform")
                    // `Widget` and `WidgetHost`: it is said on either side.
                    && !line.contains(" rejected by interface blink.mojom.Widget")
                    && !self
                        .expected_warnings
                        .iter()
                        .any(|expected| line.contains(expected))
            })
            .collect();
        assert!(problems.is_empty(), "problems in the log: {problems:#?}");
    }
}

/// How a process ended, without taking that from whoever waits for it.
#[cfg(target_os = "linux")]
fn how_it_ended(process: u32) -> String {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let id = i32::try_from(process).ok().and_then(Pid::from_raw);
    let status = id.map(|id| {
        waitid(
            WaitId::Pid(id),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        )
    });
    match status {
        Some(Ok(Some(status))) => match (status.exit_status(), status.terminating_signal()) {
            (Some(code), _) => format!("exit status {code}"),
            (None, Some(signal)) => format!("signal {signal}"),
            (None, None) => "unknown how".to_owned(),
        },
        _ => "unknown how".to_owned(),
    }
}

#[cfg(not(target_os = "linux"))]
fn how_it_ended(_process: u32) -> String {
    "unknown how".to_owned()
}

/// The state line the bridge logs when the sign-in card shows `state`.
pub(crate) fn shown(state: &str) -> String {
    format!("sign-in shown state=\"{state}\"")
}
