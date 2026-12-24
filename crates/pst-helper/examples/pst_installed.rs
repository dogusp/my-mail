//! Whether the `my-mail-pst` of a package works where the package was installed: found beside this program as my-mail finds
//! it, locked in, and able to read a file.
//!
//! `packaging/tests` puts it beside my-mail. With an argument it takes the program of that folder instead.
#![allow(clippy::unwrap_used)] // The first thing that goes wrong ends it, and says what.

#[path = "../../pst/tests/maker/mod.rs"]
mod maker;

use std::io::{Cursor, Write as _};
use std::path::PathBuf;

use maker::{Coding, File, Folder, Layout, Message, Val, props, text};
use my_mail_confine::{Helper, Limits, Program};
use my_mail_pst_helper::{Options, PstFile};

const PROGRAM: &str = "my-mail-pst";

#[tokio::main]
async fn main() {
    let folder = std::env::args_os().nth(1).map(PathBuf::from);
    let place = folder.map(|folder| folder.join(PROGRAM));
    let program = match &place {
        Some(place) => Program::at(place),
        None => Program::beside_this_one(PROGRAM).unwrap(),
    };
    let helper = Helper::start(program, Limits::default()).await.unwrap();
    let confinement = helper.confinement();
    helper.end().await;

    let offer = Message {
        props: props([
            (0x001a, text("IPM.Note")),
            (0x0037, text("The offer")),
            (0x0e07, Val::I32(1)),
            (0x1000, text("Hello Alex,\r\nhere it is.\r\n")),
        ]),
        ..Message::default()
    };
    let made = File::new(Layout::Unicode, Coding::Permute)
        .folders([Folder::new(0x500, "Inbox").messages([offer])]);
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&made.make().bytes).unwrap();
    let options = Options {
        program: place,
        ..Options::default()
    };
    let file = std::fs::File::open(file.path()).unwrap();
    let mut pst = PstFile::open(file, options).await.unwrap();
    let folders = pst.contents().await.unwrap().folders;
    let inbox = folders.iter().find(|one| one.name == "Inbox").unwrap();
    let list = pst.list(inbox.id, None).await.unwrap();
    let mut mail = Cursor::new(Vec::new());
    pst.write_message(list.items[0].id, &mut mail)
        .await
        .unwrap();
    pst.close().await;
    let mail = String::from_utf8(mail.into_inner()).unwrap();
    assert!(mail.contains("Subject: The offer") && mail.contains("here it is."));
    let mut told = std::io::stdout();
    writeln!(told, "{PROGRAM} read a message; {:?}", confinement.files).unwrap();
}
