//! Large sources: the first look and every message, timed, with the memory they take.
//!
//! `cargo bench -p my-mail-import --bench large`, on Linux: it reads the memory from `/proc`. The files have 2 GB each,
//! or as many as `IMPORT_GB` says, and 300,000 messages, or `IMPORT_MESSAGES`. They are made in the build folder and
//! deleted at the end. Each is read in a process of its own, so that the memory is that of the import alone; an
//! Outlook file is read by one more, whose memory is shown beside it.

#![expect(clippy::expect_used, reason = "a benchmark, not library code")]

#[path = "../../pst/tests/maker/mod.rs"]
mod maker;

use std::error::Error;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use maker::{Attachment, Coding, Folder, Layout, Message, Val, props, text, ticks};
use my_mail_import::{Key, Options, Overview, Source, Step};

const DAY: i64 = 1_393_841_520_000;

fn number(name: &str, otherwise: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.and_then(|own| own.parse().ok()).unwrap_or(otherwise)
}

/// The most memory a process has had, in MB.
fn peak(process: &str) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{process}/status")).unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    number.unwrap_or_default() / 1024
}

/// That of the processes this one has started.
fn peak_of_reader() -> u64 {
    let threads = std::fs::read_dir("/proc/self/task").into_iter().flatten();
    let children = threads.flatten().map(|thread| {
        let children = std::fs::read_to_string(thread.path().join("children"));
        let children = children.unwrap_or_default();
        children.split_whitespace().map(peak).max().unwrap_or(0)
    });
    children.max().unwrap_or(0)
}

fn say(name: &str, start: Instant) {
    let took = start.elapsed().as_secs_f64();
    let (own, reader) = (peak("self"), peak_of_reader());
    writeln!(
        io::stdout(),
        "{name:<34}{took:>8.1} s   peak {own:>4} MB, reader {reader:>4} MB"
    )
    .expect("a terminal");
}

/// Sizes that add up to all of it: every hundredth message has a file.
fn size_of(index: u64, count: u64, all: u64) -> u64 {
    if index.is_multiple_of(100) {
        all / (count / 100)
    } else {
        500
    }
}

fn make_mbox(path: &Path, count: u64, all: u64, has_length: bool) -> io::Result<()> {
    let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
    let line = [b'A'; 76];
    for index in 0..count {
        let lines = size_of(index, count, all) / 77;
        write!(
            out,
            "From mara@example.com Mon Mar  3 10:12:00 2014\nReceived: by mx; Mon, 3 Mar 2014 10:12:00 +0000\n\
             From: Mara Weber <mara@example.com>\nSubject: Message {index}\nMessage-ID: <{index}@example.com>\n"
        )?;
        if has_length {
            writeln!(out, "Content-Length: {}", lines * 77)?;
        }
        out.write_all(b"\n")?;
        for _ in 0..lines {
            out.write_all(&line)?;
            out.write_all(b"\n")?;
        }
        out.write_all(b"\n")?;
    }
    out.flush()
}

fn make_pst(path: &Path, count: u64, all: u64) -> io::Result<()> {
    let messages = (0..count).map(|index| {
        let mut message = Message {
            props: props([
                (0x001a, text("IPM.Note")),
                (0x0037, text(&format!("Message {index}"))),
                (0x0e06, ticks(DAY)),
                (0x0e07, Val::I32(1)),
                (0x0042, text("Mara Weber")),
                (0x0064, text("SMTP")),
                (0x0065, text("mara@example.com")),
                (0x1000, text("Hello Alex,\r\nthe offer is attached.\r\n")),
            ]),
            ..Message::default()
        };
        if index.is_multiple_of(100) {
            message.attachments.push(Attachment {
                props: props([
                    (0x3705, Val::I32(1)),
                    (0x3707, text("offer.bin")),
                    (0x3701, Val::Fill(size_of(index, count, all))),
                ]),
                ..Attachment::default()
            });
        }
        message
    });
    let folder = Folder::new(0x500, "Inbox").messages(messages);
    let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
    maker::File::new(Layout::Unicode, Coding::Permute)
        .folders([folder])
        .write(&mut out);
    out.flush()
}

/// Looks at a source and reads every message of it.
async fn go(path: PathBuf) -> Result<(), Box<dyn Error>> {
    let options = Options {
        program: Some(env!("CARGO_BIN_EXE_import-test-pst").into()),
        ..Options::default()
    };
    let mut source = Source::open(vec![path], options).await?;
    let start = Instant::now();
    let mut overview = Overview::default();
    let mut keys = Vec::<Key>::new();
    let mut look = source.look();
    let (_, left_out) = loop {
        let found = match look.next().await? {
            Step::Found(found) => found,
            Step::End(ended) => break ended.take(),
        };
        overview.add(&found);
        if let my_mail_import::Found::Messages(entries) = found {
            keys.extend(entries.iter().map(|entry| entry.key));
        }
    };
    drop(look);
    say("  the first look", start);
    let start = Instant::now();
    let out = tempfile::tempfile()?;
    let (mut bytes, mut losses) = (0, 0);
    for key in &keys {
        let (message, missing) = source.read(*key, &out).await?.take();
        bytes += message.size;
        losses += missing.len();
    }
    say("  every message", start);
    let messages = overview.sum_of(|_| true).messages;
    writeln!(
        io::stdout(),
        "  {messages} messages, {} MB written, {losses} losses, {} left out",
        bytes / 1_000_000,
        left_out.account.left_out
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1).filter(|own| own != "--bench");
    if arguments.next().as_deref() == Some("read") {
        let path = arguments.next().ok_or("no file")?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        return runtime.block_on(go(path.into()));
    }
    let all = number("IMPORT_GB", 2) * 1_000_000_000;
    let count = number("IMPORT_MESSAGES", 300_000).max(100);
    let folder = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR"))?;
    for name in ["mboxrd.mbox", "mboxcl2.mbox", "old-mail.pst"] {
        let path = folder.path().join(name);
        match name {
            "mboxrd.mbox" => make_mbox(&path, count, all, false)?,
            "mboxcl2.mbox" => make_mbox(&path, count, all, true)?,
            _ => make_pst(&path, count, all)?,
        }
        let size = std::fs::metadata(&path)?.len() / 1_000_000;
        writeln!(io::stdout(), "{name}: {size} MB")?;
        let mut child = Command::new(std::env::current_exe()?);
        let status = child.arg("read").arg(&path).status()?;
        if !status.success() {
            return Err("reading failed".into());
        }
        std::fs::remove_file(&path)?;
    }
    Ok(())
}
