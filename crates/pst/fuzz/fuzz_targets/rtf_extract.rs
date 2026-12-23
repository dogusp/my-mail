//! Any rich text, with the start that says what it was made of.
#![no_main]

#[path = "../common.rs"]
mod common;
#[path = "../../tests/maker/mod.rs"]
mod maker;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let [kind, bytes @ ..] = bytes else {
        return;
    };
    let start: &[u8] = [
        b"{\\rtf1\\fromhtml1 ".as_slice(),
        b"{\\rtf1\\fromtext ",
        b"{\\rtf1 ",
    ][usize::from(*kind) % 3];
    let text = [start, bytes].concat();
    let size = u32::try_from(text.len()).expect("a short input");
    let mut packed = [
        (size + 12).to_le_bytes(),
        size.to_le_bytes(),
        *b"MELA",
        [0; 4],
    ]
    .concat();
    packed.extend(text);
    common::read_all(common::with_rich_text(packed));
});
