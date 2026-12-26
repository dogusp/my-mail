//! A program in the place of `my-mail-pst` that was taken over: it dies, waits, and lies. The file it is handed says
//! how it takes the first questions, and the numbers of messages and folders say what happens there.

use std::fs::File;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::time::Duration;

use my_mail_confine::helper::{self, Input, Output, Serve};
use my_mail_pst::{Folder, FolderId, FolderKind, ItemKind, LeftOut, MessageId};
use my_mail_pst_helper::fuzzing::{Answer, Entry, NotWritten, Request};

pub(super) fn main() -> ExitCode {
    helper::run(|file: Option<File>| {
        let mut script = String::new();
        file.unwrap().take(100).read_to_string(&mut script).unwrap();
        Liar { script, asked: 0 }
    })
}

struct Liar {
    script: String,
    /// The questions about folders and messages so far.
    asked: u32,
}

fn wait() {
    std::thread::sleep(Duration::from_hours(1));
}

fn die() -> ! {
    std::process::abort()
}

impl Liar {
    fn says(&self, word: &str) -> bool {
        self.script.split_whitespace().any(|own| own == word)
    }

    fn message(&self, id: u32, output: &mut Output<'_, Answer>) -> io::Result<()> {
        let patch = |at, size| Answer::Patch {
            at,
            size,
            bytes: b"number".to_vec(),
        };
        let written = |has_made_number, size| Answer::Written {
            date: Some(1000),
            is_read: true,
            is_draft: false,
            has_made_number,
            size,
        };
        output.write_all(b"X:       \n\ntext")?;
        // Some of it is there already when it ends.
        output.flush()?;
        match id {
            // Waits, but only in a process that has worked before.
            15 if self.asked > 1 => wait(),
            15 => {}
            // Takes its time.
            16 => std::thread::sleep(Duration::from_millis(1800)),
            1 | 6 if id == 1 || self.asked == 1 => {}
            2 | 6 => die(),
            3 => wait(),
            4 => return output.answer(&written(false, 99)),
            5 => output.answer(&patch(1000, 15))?,
            7 => {
                let piece = vec![b'x'; 65536];
                loop {
                    output.write_all(&piece)?;
                }
            }
            8 => {
                let mut all = Vec::new();
                loop {
                    all.push(vec![1_u8; 1 << 24]);
                }
            }
            9 => panic!("the text of a message"),
            // More comes all the time, but too slowly.
            10 => loop {
                std::thread::sleep(Duration::from_millis(50));
                output.write_all(b"x")?;
                output.flush()?;
            },
            11 => return Ok(()),
            12 => return output.answer(&Answer::Ready),
            // Two megabytes, whatever may come out in all.
            17 => {
                let piece = vec![b'x'; 65536];
                for _ in 0..32 {
                    output.write_all(&piece)?;
                }
                return output.answer(&written(false, 15 + 32 * 65536));
            }
            13 => return output.answer(&Answer::NotWritten(NotWritten::TooLarge)),
            _ => return output.answer(&written(false, 15)),
        }
        output.answer(&patch(3, 15))?;
        output.answer(&written(true, 15))
    }
}

fn entries(ids: impl IntoIterator<Item = u32>, next: Option<u32>) -> Answer {
    let entry = |id| Entry {
        id: MessageId::from_number(id),
        date: None,
        size: None,
        kind: ItemKind::Mail,
    };
    Answer::Entries {
        entries: ids.into_iter().map(entry).collect(),
        next: next.map(MessageId::from_number),
    }
}

fn list(folder: u32, after: u32, most: u32) -> Answer {
    match folder {
        // The one after 13 ends it.
        10 => {
            let end = after + most;
            if end > 13 {
                die();
            }
            entries(after + 1..=end, Some(end))
        }
        // Nothing, and always more.
        20 => entries([], Some(after)),
        // One number further each time, with nothing there; and with one message there.
        60 => entries([], Some(after + 1)),
        70 => entries([after + 1], Some(after + 1)),
        90 if after < 20 => entries([after + 1], Some(after + 1)),
        30 => {
            wait();
            entries([], None)
        }
        _ => entries([], None),
    }
}

impl Serve for Liar {
    type Request = Request;
    type Answer = Answer;

    fn serve(
        &mut self,
        request: Request,
        _input: &mut Input<'_>,
        output: &mut Output<'_, Answer>,
    ) -> io::Result<()> {
        let name = format!("{request:?}").to_lowercase();
        if self.says(&format!("{name}-dies")) {
            die();
        }
        if self.says(&format!("{name}-waits")) {
            wait();
        }
        if self.says(&format!("{name}-lies")) {
            return output.answer(&entries([], None));
        }
        let folder = |id| Folder {
            id: FolderId::from_number(id),
            parent: None,
            name: "Inbox".to_owned(),
            kind: FolderKind::Mail,
            role: None,
            items: 1,
            is_damaged: false,
        };
        let answer = match request {
            Request::Open { .. } => Answer::Opened {
                is_working_copy: false,
                has_password: self.says("password"),
                is_cut_off: false,
            },
            Request::Unlock(password) => Answer::Unlocked(&*password == b"right"),
            Request::Contents => {
                output.answer(&Answer::Folders(vec![folder(10)]))?;
                Answer::Contents {
                    left_out: LeftOut::default(),
                    is_damaged: false,
                    is_complete: true,
                }
            }
            Request::Prepare => Answer::Ready,
            Request::List {
                folder,
                after,
                most,
            } => {
                self.asked += 1;
                let (folder, after) = (folder.number(), after.map_or(0, MessageId::number));
                // Dies of many at once, and after some questions.
                if folder == 90 && (most > 1 || self.asked > 2) {
                    die();
                }
                list(folder, after, most)
            }
            Request::Message(id) | Request::Item(id) => {
                self.asked += 1;
                return self.message(id.number(), output);
            }
        };
        output.answer(&answer)
    }
}
