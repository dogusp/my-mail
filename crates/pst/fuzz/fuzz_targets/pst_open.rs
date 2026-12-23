//! Any bytes are read without a panic, in bounded memory and time.
#![no_main]

#[path = "../common.rs"]
mod common;
#[path = "../../tests/maker/mod.rs"]
mod maker;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| common::read_all(bytes.to_vec()));
