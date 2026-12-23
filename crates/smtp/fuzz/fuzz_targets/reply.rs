//! Any bytes as a server's answers: the same ones however the network cuts them, within their limits.
//! The first byte is the size of the pieces.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_smtp::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::reply(input));
