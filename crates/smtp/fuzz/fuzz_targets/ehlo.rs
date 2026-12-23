//! Any bytes as the answer to `EHLO`.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_smtp::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::ehlo(input));
