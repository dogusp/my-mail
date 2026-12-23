//! What reaches a helper through its channel. It comes from my-mail, but a stranger's bytes are in it.
#![no_main]

use std::io::{self, Read, Write};

use libfuzzer_sys::fuzz_target;
use my_mail_confine::fuzzing::serve;
use my_mail_confine::helper::{Input, Output, Serve};

struct Copier {
    copied: usize,
}

impl Serve for Copier {
    type Request = (bool, Vec<u8>, Option<String>);
    type Answer = (Vec<u8>, Option<String>);

    fn serve(
        &mut self,
        (reads, bytes, text): Self::Request,
        input: &mut Input<'_>,
        output: &mut Output<'_, Self::Answer>,
    ) -> io::Result<()> {
        if reads {
            let mut content = Vec::new();
            input.read_to_end(&mut content)?;
            self.copied += content.len();
            output.write_all(&content)?;
        }
        match output.answer(&(bytes, text)) {
            // A small limit in the hello.
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(()),
            other => other,
        }
    }
}

fuzz_target!(|told: &[u8]| {
    let mut work = Copier { copied: 0 };
    let mut said = Vec::new();
    // Half of them with a hello in front, so that the rest is reached soon.
    let hello = b"\x01\x1b\0\0\0my-mail\x01\x011\0\0\0\x40\0\0\0\0\0\x10\0\x2c\x01\0\0\0";
    let told = match told.split_first() {
        Some((1, rest)) => [&hello[..], rest].concat(),
        _ => told.to_vec(),
    };
    serve(&mut work, &told[..], &mut said, "1");
    assert!(work.copied <= told.len());
});
