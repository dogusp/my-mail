//! A whole conversation with a server that says anything: sign-in, envelope, message. Whatever it says,
//! the result must be true: never "not sent" when it has the whole message and refused nothing, never
//! "sent" when it has not, and never the end of a message without the caller's mark. A byte of 255 ends
//! one thing the server says.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_smtp::fuzzing;

fuzz_target!(|input: &[u8]| fuzzing::conversation(input));
