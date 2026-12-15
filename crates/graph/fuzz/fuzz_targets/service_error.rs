//! Any status and body as Microsoft Graph's error answer.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|input: (u16, &[u8])| fuzzing::service_error(input.0, input.1));
