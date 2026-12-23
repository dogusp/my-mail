//! A large file, sound and with a broken tree, and messages built to take long.
//!
//! `cargo bench -p my-mail-pst --bench large`, on Linux: it reads the memory from `/proc`. The file has 2 GB, or as
//! many as `PST_GB` says, and 100,000 messages, or `PST_MESSAGES`. It is made in the build folder and deleted at the
//! end. Each measurement runs in a process of its own, so that the memory is that of the reader alone.

#![expect(clippy::expect_used, reason = "a benchmark, not library code")]

#[path = "../tests/maker/mod.rs"]
mod maker;
#[path = "../tests/support/mod.rs"]
mod support;

use std::error::Error;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use maker::{Attachment, Coding, Folder, Layout, Message, Val, What, props, text};
use my_mail_pst::{MessageId, Options, Output, Patch, Pst};
use support::{mail, recipient};

/// The most memory the process has had, in MB.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    number.unwrap_or_default() / 1024
}

fn measure<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let mut out = io::stdout();
    let took = start.elapsed().as_secs_f64() * 1000.0;
    writeln!(out, "{name:<52}{took:>10.1} ms   peak {:>4} MB", peak()).expect("a terminal");
    result
}

/// Counts what it gets.
#[derive(Default)]
struct Count(u64);

impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Output for Count {
    fn patch(&mut self, _: Patch<'_>) -> io::Result<()> {
        Ok(())
    }
}

fn number(name: &str, otherwise: u64) -> u64 {
    let value = std::env::var(name).ok();
    value.and_then(|own| own.parse().ok()).unwrap_or(otherwise)
}

fn attached(name: &str, size: u64) -> Attachment {
    Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (0x3707, text(name)),
            (0x3701, Val::Fill(size)),
        ]),
        ..Attachment::default()
    }
}

/// Makes the file. Gives the place of the top page of the nodes.
fn make(path: &Path) -> Result<u64, Box<dyn Error>> {
    let count = number("PST_MESSAGES", 100_000).max(100);
    let size = number("PST_GB", 2) * 1_000_000_000;
    // One very large file, a hundred large ones, and the rest small.
    let largest = (size / 4).min(2_000_000_000);
    let large = (size - largest) / 100;
    let messages = (0..count).map(|index| {
        let mut message = mail(&format!("Message {index}"));
        if index == 1 {
            message.attachments.push(attached("largest.bin", largest));
        } else if index % (count / 100) == 0 {
            message.attachments.push(attached("large.bin", large));
        }
        message
    });
    let folder = Folder::new(0x500, "Inbox").messages(messages);
    let file = maker::File::new(Layout::Unicode, Coding::Permute).folders([folder]);
    let mut out = BufWriter::with_capacity(1 << 20, File::create(path)?);
    let parts = file.write(&mut out);
    out.flush()?;
    let top = parts
        .iter()
        .rfind(|part| matches!(part.what, What::NodePage(1..)));
    Ok(top.ok_or("a small tree")?.range.start)
}

/// Reads all of the file.
fn read(path: &Path) -> Result<(), Box<dyn Error>> {
    let file = File::open(path)?;
    let mut pst = measure("open", || Pst::open(file, Options::default()))?;
    let contents = measure("what is in it", || pst.contents())?;
    let folder = contents.folders.first().ok_or("no folder")?.id;
    let mut ids = Vec::<MessageId>::new();
    measure("the list of messages", || {
        while let Some(entry) = support::next(&mut pst, folder, ids.last().copied())? {
            ids.push(entry.id);
        }
        Ok::<_, my_mail_pst::PstError>(())
    })?;
    let mut count = Count::default();
    let mut lost = 0;
    measure("every message", || {
        for id in &ids {
            lost += pst.write_message(*id, &mut count)?.losses.len();
        }
        Ok::<_, my_mail_pst::MessageError>(())
    })?;
    writeln!(
        io::stdout(),
        "  {} messages, {} MB written, {lost} losses, damaged: {}",
        ids.len(),
        count.0 / 1_000_000,
        contents.is_damaged
    )?;
    Ok(())
}

/// Rich text as it is without packing.
fn rich(text: &str) -> Val {
    let size = u32::try_from(text.len()).expect("a short text");
    let mut bytes = [
        (size + 12).to_le_bytes(),
        size.to_le_bytes(),
        *b"MELA",
        [0; 4],
    ]
    .concat();
    bytes.extend(text.bytes());
    Val::Bin(bytes)
}

fn hostile() {
    let first = MessageId::from_number(0x10000 << 5 | 4);
    let one = |name: &str, message: Message| {
        let folder = Folder::new(0x500, "Inbox").messages([message]);
        let mut file = maker::File::new(Layout::Unicode, Coding::None).folders([folder]);
        // Equal parts once: the smaller the file, the worse.
        file.is_shared = true;
        let made = file.make();
        let mut pst = support::open(made.bytes);
        // Refused is a good answer too.
        let told = measure(name, || pst.write_message(first, &mut Count::default()));
        let told = told.map_or_else(
            |error| error.to_string(),
            |told| format!("{:?}", told.losses),
        );
        writeln!(io::stdout(), "  {told:.70}").expect("a terminal");
    };
    let without_text = |value: Val| {
        let mut message = mail("a");
        message.props.remove(&0x1000);
        message.props.insert(0x1009, value);
        message
    };
    for (name, start, unit) in [
        ("rich text: 4 million braces", "", "{"),
        ("rich text: 1 million groups", "", "{\\b}"),
        (
            "rich text: bytes of many code pages",
            "\\fromtext ",
            "{\\f1\\'e4}",
        ),
        ("rich text: many tags", "\\fromhtml1 ", "{\\*\\htmltag <a>}"),
        (
            "rich text: fonts without end",
            "{\\fonttbl",
            "{\\f1\\fcharset162 a;}",
        ),
    ] {
        let text = format!(
            "{{\\rtf1\\ansi{start}{}",
            unit.repeat(4_000_000 / unit.len())
        );
        one(name, without_text(rich(&text)));
    }
    // Runs of 17 bytes from two: 8.5 to one.
    let mut packed = Vec::new();
    while packed.len() < 4_000_000 {
        packed.extend([
            0xff, 0, 0xf, 0, 0xf, 0, 0xf, 0, 0xf, 0, 0xf, 0, 0xf, 0, 0xf, 0, 0xf,
        ]);
    }
    let size = u32::try_from(packed.len()).expect("a short text");
    let crc = maker::crc(&packed).to_le_bytes();
    let mut value = [
        (size + 12).to_le_bytes(),
        [0xff, 0xff, 0xff, 0x7f],
        *b"LZFu",
        crc,
    ]
    .concat();
    value.extend(packed);
    one(
        "rich text packed as far as it goes",
        without_text(Val::Bin(value)),
    );

    let mut message = mail("a");
    message.recipients = (0..50_000)
        .map(|n| recipient(1, &format!("Person {n}"), &format!("p{n}@example.com")))
        .collect();
    one("50,000 people", message);
    let mut message = mail("a");
    message.attachments = (0..20_000)
        .map(|n| attached(&format!("{n}.bin"), 100))
        .collect();
    one("20,000 files", message);
    for (name, unit) in [
        ("<b><p>", "<b><p>"),
        ("<table><b>x", "<table><b>x"),
        ("<", "<"),
    ] {
        let mut inner = mail("i");
        inner.props.remove(&0x1000);
        let html = unit.repeat(60_000 / unit.len());
        inner.props.insert(0x1013, Val::Bin(html.into_bytes()));
        let mut message = mail("a");
        message.attachments = (0..3000)
            .map(|_| Attachment {
                props: props([(0x3705, Val::I32(5)), (0x3001, text("m"))]),
                message: Some(Box::new(inner.clone())),
                is_missing: false,
            })
            .collect();
        one(&format!("3,000 attached messages of {name}"), message);
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments = std::env::args().collect::<Vec<_>>();
    if let [_, what, path] = arguments.as_slice() {
        match what.as_str() {
            "read" => return read(Path::new(path)),
            "hostile" => {
                hostile();
                return Ok(());
            }
            _ => {}
        }
    }
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("large.pst");
    let run = |what: &str| -> Result<(), Box<dyn Error>> {
        let status = Command::new(std::env::current_exe()?)
            .arg(what)
            .arg(&path)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(what.into())
        }
    };
    let result = (|| {
        let top = make(&path)?;
        let size = std::fs::metadata(&path)?.len() / 1_000_000;
        writeln!(io::stdout(), "a file of {size} MB")?;
        run("read")?;
        // Without the top of the tree every page has to be looked for.
        let mut file = OpenOptions::new().write(true).open(&path)?;
        file.seek(SeekFrom::Start(top))?;
        file.write_all(&[0; 512])?;
        drop(file);
        writeln!(io::stdout(), "the same with a broken tree")?;
        run("read")
    })();
    std::fs::remove_file(&path)?;
    result?;
    run("hostile")
}
