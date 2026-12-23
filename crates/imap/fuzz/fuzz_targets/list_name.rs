//! Any bytes as the name of a folder: it can be sent back exactly as it came.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_imap::fuzzing;

fuzz_target!(|input: (bool, &[u8])| fuzzing::list_name(input.1, input.0));
