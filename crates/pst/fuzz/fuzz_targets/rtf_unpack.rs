//! Any bytes as packed rich text.
#![no_main]

#[path = "../common.rs"]
mod common;
#[path = "../../tests/maker/mod.rs"]
mod maker;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let mut packed = Vec::with_capacity(bytes.len() + 16);
    packed.extend((u32::try_from(bytes.len()).expect("a short input") + 12).to_le_bytes());
    packed.extend([0xff, 0xff, 0, 0]);
    packed.extend(b"LZFu");
    packed.extend(maker::crc(bytes).to_le_bytes());
    packed.extend(bytes);
    common::read_all(common::with_rich_text(packed));
});
