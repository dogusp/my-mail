//! Any file: whatever the first look finds can be read, twice the same, and nothing is written into it.
#![no_main]

use std::io::Read as _;

use libfuzzer_sys::fuzz_target;
use my_mail_import::{Found, Options, Source, Step};

fuzz_target!(|bytes: &[u8]| {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.mbox");
        // Most bytes are no mail file: half of them get a beginning.
        let bytes = match bytes.split_first() {
            Some((0..128, rest)) => [b"From a@b Mon Mar  3 10:12:00 2014\nX-A: 1\n", rest].concat(),
            _ => bytes.to_vec(),
        };
        std::fs::write(&path, &bytes).unwrap();
        let options = Options { program: Some("/nowhere".into()), ..Options::default() };
        let Ok(mut source) = Source::open(vec![path.clone()], options).await else {
            return;
        };
        let mut entries = Vec::new();
        let mut look = source.look();
        let (_, losses) = loop {
            match look.next().await.unwrap() {
                Step::Found(Found::Messages(some)) => entries.extend(some),
                Step::Found(_) => {}
                Step::End(ended) => break ended.take(),
            }
        };
        let account = losses.account;
        assert_eq!(account.seen, account.given + account.left_out);
        assert_eq!(account.given, entries.len() as u64);
        drop(look);
        assert!(entries.is_sorted_by(|a, b| a.key < b.key));
        let mut read = async |entry: &my_mail_import::Entry| {
            let mut out = tempfile::tempfile().unwrap();
            let (message, losses) = source.read(entry.key, &out).await.unwrap().take();
            let mut written = Vec::new();
            out.read_to_end(&mut written).unwrap();
            assert_eq!(written.len() as u64, message.size);
            assert!(entry.date.is_none_or(|date| date == message.date));
            // Every line end can grow by one byte, and nothing else does.
            assert!(message.size <= 2 * bytes.len() as u64);
            (message, losses, written)
        };
        for entry in &entries {
            let first = read(entry).await;
            assert!(first == read(entry).await);
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    });
});
