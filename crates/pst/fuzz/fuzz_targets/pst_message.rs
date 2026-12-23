//! A file with changes in its structures, whose checksums are right again: nothing but the reader's own checks is
//! between them and it.
#![no_main]

#[path = "../common.rs"]
mod common;
#[path = "../../tests/maker/mod.rs"]
mod maker;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let [layout, changes @ ..] = bytes else {
        return;
    };
    let layout = maker::LAYOUTS[usize::from(*layout) % 3];
    let mut made = common::small(layout).make();
    // Which part, where in it, and four bytes to put there.
    for change in changes.chunks_exact(8) {
        let word = |at: usize| usize::from(u16::from_le_bytes([change[at], change[at + 1]]));
        let part = &made.parts[word(0) % made.parts.len()];
        let start = usize::try_from(part.range.start).expect("a small file");
        let size = usize::try_from(part.range.end).expect("a small file") - start;
        // More often at the ends, where the structures are.
        let at = match word(2) {
            at if at & 0x8000 == 0 => at % size,
            at => size - 1 - at % size.min(256),
        };
        let at = at.min(size - 4);
        made.bytes[start + at..][..4].copy_from_slice(&change[4..]);
    }
    maker::mend(&mut made, layout);
    common::read_all(made.bytes);
});
