//! A file from outside, such as one that Outlook made. It is named by `PST_SAMPLE` and never part of the
//! repository; only numbers are shown, nothing of what is in it.
//!
//! `PST_SAMPLE=/path/to/file.pst cargo test -p my-mail-pst --test sample -- --ignored --nocapture`

mod maker;
mod support;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;

use my_mail_mime::Mime;
use my_mail_pst::{MessageError, Options, Pst};
use support::next;

#[test]
#[ignore = "needs a file in PST_SAMPLE"]
fn a_file_from_outside() {
    let file = File::open(std::env::var_os("PST_SAMPLE").unwrap()).unwrap();
    let mut pst = Pst::open(file, Options::default()).unwrap();
    let mut told = std::io::stdout();
    writeln!(told, "{:?}", pst.about()).unwrap();
    let contents = pst.contents().unwrap();
    writeln!(
        told,
        "{} folders, {:?}, damaged: {}, complete: {}",
        contents.folders.len(),
        contents.left_out,
        contents.is_damaged,
        contents.is_complete
    )
    .unwrap();
    let mut results = BTreeMap::<String, u64>::new();
    let mut losses = BTreeMap::<String, u64>::new();
    for folder in &contents.folders {
        writeln!(
            told,
            "  {:?} {:?}: {} items",
            folder.kind, folder.role, folder.items
        )
        .unwrap();
        let mut last = None;
        while let Some(entry) = next(&mut pst, folder.id, last).unwrap() {
            last = Some(entry.id);
            let mut out = Vec::new();
            let result = match pst.write_message(entry.id, &mut out) {
                Ok(written) => {
                    assert!(Mime::read(out).is_ok());
                    for loss in &written.losses {
                        *losses.entry(format!("{:?}", loss.what)).or_default() += 1;
                    }
                    format!("{:?}, header {:?}", written.body, written.header)
                }
                Err(MessageError::NotMail(kind)) => format!("no mail: {kind:?}"),
                Err(error) => format!("{error}"),
            };
            *results.entry(result).or_default() += 1;
        }
    }
    writeln!(told, "{results:#?}\nlosses {losses:#?}").unwrap();
}
