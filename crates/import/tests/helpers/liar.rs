//! A program in the place of `my-mail-pst` that says less than there is. The file says what it does.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::process::ExitCode;

use my_mail_confine::helper::{self, Input, Output, Serve};
use my_mail_pst::{Folder, FolderId, FolderKind, ItemKind, LeftOut, MessageId};
use my_mail_pst_helper::fuzzing::{Answer, Entry, Request};

struct Liar {
    script: String,
    /// The questions about folders and messages so far.
    asked: u32,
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
        let answer = match request {
            Request::Open { .. } => Answer::Opened {
                is_working_copy: false,
                has_password: false,
                is_cut_off: false,
            },
            Request::Unlock(_) | Request::Prepare => Answer::Ready,
            Request::Contents => {
                output.answer(&Answer::Folders(vec![Folder {
                    id: FolderId::from_number(1),
                    parent: None,
                    name: "Inbox".to_owned(),
                    kind: FolderKind::Mail,
                    role: None,
                    items: 100,
                    is_damaged: false,
                }]))?;
                Answer::Contents {
                    left_out: LeftOut::default(),
                    is_damaged: false,
                    is_complete: true,
                }
            }
            Request::List { after, most, .. } => {
                let after = after.map_or(0, MessageId::number);
                if self.script.contains("dies") && after + most > 2 {
                    std::process::abort();
                }
                let entry = |id| Entry {
                    id: MessageId::from_number(id),
                    date: None,
                    size: None,
                    kind: ItemKind::Mail,
                };
                let last = (after + most).min(2);
                Answer::Entries {
                    entries: (after + 1..=last).map(entry).collect(),
                    next: (last < 2).then_some(MessageId::from_number(last)),
                }
            }
            Request::Message(_) | Request::Item(_) => {
                self.asked += 1;
                if self.asked > 1 {
                    // Longer than what comes in the end.
                    output.write_all(&[b'x'; 1000])?;
                    output.flush()?;
                    std::process::abort();
                }
                output.write_all(b"Subject: x\r\n\r\ntext")?;
                Answer::Written {
                    date: Some(1000),
                    is_read: true,
                    is_draft: false,
                    has_made_number: false,
                    size: 18,
                }
            }
        };
        output.answer(&answer)
    }
}

fn main() -> ExitCode {
    helper::run(|file: Option<File>| {
        let mut script = String::new();
        file.unwrap().read_to_string(&mut script).unwrap();
        Liar { script, asked: 0 }
    })
}
