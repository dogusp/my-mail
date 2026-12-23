//! Any bytes as the answers of a server: never a panic, always progress.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_imap::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::response(input));
