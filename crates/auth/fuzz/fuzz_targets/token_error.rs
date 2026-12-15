//! Any body of an error from the token endpoint, at every stage: never a panic, and what is kept
//! of Microsoft's text is short, on its lines, and free of control and invisible characters.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_auth::fuzzing;

fuzz_target!(|body: &[u8]| fuzzing::token_error(body));
