//! Any bytes as a certificate whose signer is shown.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_discover::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::certificate(input));
