//! Any bytes as the structure of a mail: bounded, and every part has a number of its own.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_imap::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::body_structure(input));
