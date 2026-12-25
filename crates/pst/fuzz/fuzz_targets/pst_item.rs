//! Any bytes where an appointment has its repetition or its time zone, and a list its members.
#![no_main]

#[path = "../common.rs"]
mod common;
#[path = "../../tests/maker/mod.rs"]
mod maker;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let [which, bytes @ ..] = bytes else {
        return;
    };
    common::read_all(common::with_packed(*which, bytes.to_vec()));
});
