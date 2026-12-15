//! Any `WWW-Authenticate` header value, read for a Conditional Access claims challenge.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|value: &[u8]| fuzzing::www_authenticate(value));
