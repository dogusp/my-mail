//! Whatever happens to a source: what was in it comes out, or it is told that something is missing.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "../../pst/tests/maker/mod.rs"]
mod maker;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use common::{DAY, look, options, put};
use maker::{Coding, File, Folder, LAYOUTS, Message, Val, props, text, ticks};
use my_mail_import::{Source, Step};
use proptest::prelude::*;

/// What can be brought in.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Mbox,
    Thunderbird,
    Takeout,
    Apple,
    Single,
    Outlook(usize),
}

/// What happens to one of its files.
#[derive(Debug, Clone)]
enum Damage {
    Nothing,
    /// A bad disk leaves zeros.
    Hole {
        at: f64,
        length: usize,
    },
    /// A copy that was not finished.
    Cut {
        at: f64,
    },
    /// Bytes that are others.
    Other {
        at: Vec<(f64, u8)>,
    },
}

fn mail(index: usize) -> String {
    let word = format!("word{index} ").repeat(20 + index % 50);
    let header = format!(
        "Subject: Offer {index}\nFrom: mara@example.com\nDate: Mon, 3 Mar 2014 10:12:00 +0000\nMessage-ID: <{index}@example.com>\n"
    );
    if index.is_multiple_of(2) {
        return format!("{header}\nDear Alex,\n{word}\n");
    }
    format!(
        "{header}Content-Type: multipart/mixed; boundary=\"b{index}\"\n\n--b{index}\n\nDear Alex,\n\n{word}\n--b{index}--\n"
    )
}

fn mbox(from: usize, to: usize, more: &str) -> String {
    let line = "From mara@example.com Mon Mar  3 10:12:00 2014\n";
    let all = (from..to).map(|index| format!("{line}{more}{}\n", mail(index)));
    all.collect()
}

fn outlook(layout: usize, count: usize) -> Vec<u8> {
    let note = |index: usize| Message {
        props: props([
            (0x001a, text("IPM.Note")),
            (0x0037, text(&format!("Offer {index}"))),
            (0x0e06, ticks(DAY)),
            (0x0e07, Val::I32(1)),
            (0x0042, text("Mara")),
            (0x0064, text("SMTP")),
            (0x0065, text("mara@example.com")),
            (0x1000, text(&mail(index))),
        ]),
        ..Message::default()
    };
    let half = count / 2;
    let mut inbox = Folder::new(0x500, "Inbox").messages((0..half).map(note));
    inbox.folders = vec![Folder::new(0x501, "Rome").messages((half..count).map(note))];
    let file = File::new(LAYOUTS[layout], Coding::Permute).folders([inbox]);
    file.make().bytes
}

/// Writes a source with so many messages. The files with mail in them can be damaged.
fn make(root: &Path, kind: Kind, count: usize) -> (PathBuf, Vec<PathBuf>) {
    let half = count / 2;
    let files = match kind {
        Kind::Mbox => vec![put(root, "a.mbox", mbox(0, count, ""))],
        Kind::Thunderbird => {
            put(root, "a/Inbox.msf", "index");
            let marks = "X-Mozilla-Status: 0001\nX-Mozilla-Status2: 00000000\n";
            vec![
                put(root, "a/Inbox", mbox(0, half, marks)),
                put(root, "a/Inbox.sbd/Rome", mbox(half, count, marks)),
            ]
        }
        Kind::Takeout => {
            let labels = "X-GM-THRID: 14\nX-Gmail-Labels: Work,Opened\n";
            vec![put(root, "a/All mail.mbox", mbox(0, count, labels))]
        }
        Kind::Apple => vec![
            put(root, "a/Work.mbox/mbox", mbox(0, half, "")),
            put(root, "a/Rome.mbox/mbox", mbox(half, count, "")),
        ],
        Kind::Single => {
            let one = |index: usize| put(root, &format!("a/{index:03}.eml"), mail(index));
            (0..count).map(one).collect()
        }
        Kind::Outlook(layout) => vec![put(root, "a.pst", outlook(layout, count))],
    };
    let place = match kind {
        Kind::Mbox | Kind::Outlook(_) => files[0].clone(),
        _ => root.join("a"),
    };
    (place, files)
}

fn damage(path: &Path, damage: &Damage) {
    let mut bytes = std::fs::read(path).unwrap();
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let place = |at: f64| ((bytes.len() as f64 * at) as usize).min(bytes.len() - 1);
    match damage {
        Damage::Nothing => {}
        Damage::Hole { at, length } => {
            let start = place(*at);
            let end = (start + length).min(bytes.len());
            bytes[start..end].fill(0);
        }
        Damage::Cut { at } => {
            let end = place(*at);
            bytes.truncate(end);
        }
        Damage::Other { at } => {
            let places = at.iter().map(|(at, bits)| (place(*at), *bits));
            for (place, bits) in places.collect::<Vec<_>>() {
                bytes[place] ^= bits;
            }
        }
    }
    std::fs::write(path, bytes).unwrap();
}

/// What came out of a source.
struct Out {
    messages: Vec<Vec<u8>>,
    /// Whether the person hears that something is wrong.
    is_told: bool,
    what: String,
}

async fn bring(place: PathBuf) -> Out {
    let nothing = Out {
        messages: Vec::new(),
        is_told: true,
        what: String::new(),
    };
    let Ok(mut source) = Source::open(vec![place], options()).await else {
        return nothing;
    };
    // `look` fails if it fails, which is told too.
    let mut going = source.look();
    loop {
        match going.next().await {
            Ok(Step::Found(_)) => {}
            Ok(Step::End(_)) => break,
            Err(_) => return nothing,
        }
    }
    drop(going);
    let seen = look(&mut source).await;
    let expected = |what: &my_mail_import::What| matches!(what, my_mail_import::What::Aside(_));
    let mut is_told = !seen.losses.left_out.iter().all(|own| expected(&own.what));
    let mut what = format!("{:?}", seen.losses);
    let mut messages = Vec::new();
    for entry in &seen.entries {
        let mut out = tempfile::tempfile().unwrap();
        match source.read(entry.key, &out).await {
            Ok(given) => {
                let (_, losses) = given.take();
                if !losses.is_empty() {
                    is_told = true;
                    what = format!("{losses:?}");
                }
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(&mut out, &mut bytes).unwrap();
                messages.push(bytes);
            }
            Err(_) => is_told = true,
        }
    }
    Out {
        messages,
        is_told,
        what,
    }
}

fn kinds() -> impl Strategy<Value = Kind> {
    prop_oneof![
        1 => Just(Kind::Mbox),
        1 => Just(Kind::Thunderbird),
        1 => Just(Kind::Takeout),
        1 => Just(Kind::Apple),
        1 => Just(Kind::Single),
        // As often as all others: it has the most ways to be damaged.
        5 => (0..3_usize).prop_map(Kind::Outlook),
    ]
}

fn damages() -> impl Strategy<Value = Damage> {
    prop_oneof![
        1 => Just(Damage::Nothing),
        6 => (0.0..1.0, 512..100_000_usize).prop_map(|(at, length)| Damage::Hole { at, length }),
        2 => (0.0..1.0).prop_map(|at| Damage::Cut { at }),
        3 => proptest::collection::vec((0.0..1.0, 1..=255_u8), 1..6)
            .prop_map(|at| Damage::Other { at }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 150, max_shrink_iters: 100, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn nothing_vanishes_untold(kind in kinds(), which in 0..100_usize, harm in damages(), count in 2..120_usize) {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        runtime.block_on(async {
            let folder = tempfile::tempdir().unwrap();
            let (place, files) = make(folder.path(), kind, count);
            let whole = bring(place.clone()).await;
            assert_eq!(whole.messages.len(), count);
            assert!(!whole.is_told, "nothing is wrong yet: {}", whole.what);
            damage(&files[which % files.len()], &harm);
            // `look` compares what was seen with what became of it, every time.
            let out = bring(place).await;
            // In a text nobody can see that a letter is another one, or where it was to end: tests/healthy.rs counts how
            // often it is noticed.
            let is_silent = matches!(harm, Damage::Cut { .. } | Damage::Other { .. });
            if is_silent && !matches!(kind, Kind::Outlook(_)) {
                return;
            }
            let came = out.messages.iter().collect::<HashSet<_>>();
            let missing = whole.messages.iter().filter(|own| !came.contains(own)).count();
            assert!(missing == 0 || out.is_told, "{missing} of {count} are missing or changed, and nobody says so");
        });
    }
}
