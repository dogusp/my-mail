//! Any bytes as modified UTF-7: what is read is written the same.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_imap::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::mutf7(input));
