//! What a program that was taken over can say about a file: whatever is let through is in order and within the limits.
#![no_main]

use std::collections::HashSet;

use libfuzzer_sys::fuzz_target;
use my_mail_confine::fuzzing::listen;
use my_mail_confine::{Event, Limits};
use my_mail_pst::ItemKind;
use my_mail_pst_helper::fuzzing::{Answer, Content, Listing, Survey, Task, Thing};

/// Answers and content, each after a byte that says which and one or two for its length.
fn frames(mut bytes: &[u8]) -> Vec<u8> {
    let mut said = Vec::new();
    while let Some((head, rest)) = bytes.split_first() {
        let length = usize::from(head >> 1).min(rest.len());
        let (body, rest) = rest.split_at(length);
        said.push(if head & 1 == 0 { 0x83 } else { 0x84 });
        said.extend(u32::try_from(length).unwrap().to_le_bytes());
        said.extend(body);
        bytes = rest;
    }
    said.extend([0x85, 0, 0, 0, 0]);
    said
}

fn go<T: Task>(
    said: &[u8],
    mut task: T,
    mut patched: impl FnMut(u64, u64, &[u8]),
) -> Option<T::Done> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut is_sound = true;
    let mut size = 0;
    runtime.block_on(listen::<Answer, _>(
        &(),
        tokio::io::empty(),
        said,
        tokio::io::sink(),
        &Limits::default(),
        |event| {
            if !is_sound {
                return;
            }
            is_sound = match event {
                Event::Answer(answer) => task.answer(answer).is_ok(),
                Event::Content(piece) => {
                    let result = task.content(piece.len());
                    size += piece.len() as u64;
                    result.is_ok()
                }
            };
            if is_sound && let Some((at, bytes)) = task.patch() {
                patched(size, at, &bytes);
            }
        },
    ));
    is_sound.then(|| task.done().ok()).flatten()
}

fuzz_target!(|bytes: &[u8]| {
    let Some((which, bytes)) = bytes.split_first() else {
        return;
    };
    let said = frames(bytes);
    let none = |_, _, _: &[u8]| panic!("bytes for no message");
    match which % 4 {
        0 => {
            if let Some(Ok(contents)) = go(&said, Survey::default(), none) {
                let mut known = HashSet::new();
                for folder in &contents.folders {
                    assert!(folder.parent.is_none_or(|parent| known.contains(&parent)));
                    assert!(known.insert(folder.id));
                }
                contents.mail();
            }
        }
        1 => {
            if let Some(Ok((entries, next))) = go(&said, Listing::new(None, 5), none) {
                assert!(entries.len() <= 5 && entries.is_sorted_by(|a, b| a.id < b.id));
                assert!(next.is_none_or(|next| entries.iter().all(|entry| entry.id <= next)));
            }
        }
        2 => {
            if let Some(Ok((kind, _))) = go(&said, Thing::default(), none) {
                assert!(matches!(kind, ItemKind::Calendar | ItemKind::Contact));
            }
        }
        _ => {
            let mut content = 0;
            let whole = go(&said, Content::default(), |size, at, bytes| {
                assert!(at + bytes.len() as u64 <= size);
                content = size;
            });
            if let Some(Ok(whole)) = whole {
                assert!(content == 0 || whole.size == content);
            }
        }
    }
});
