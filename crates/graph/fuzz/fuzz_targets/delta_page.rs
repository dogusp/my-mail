//! Any bytes as a delta answer, read as a page of folders and as a page of messages: never a
//! panic, and every promise of the records kept.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|body: &[u8]| fuzzing::delta_page(body));
