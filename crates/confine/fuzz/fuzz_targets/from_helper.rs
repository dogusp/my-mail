//! What a helper that was taken over can say to my-mail: no panic, no end that never comes, and never more than the
//! limits.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_confine::fuzzing::{Outcome, listen};
use my_mail_confine::{Event, Limits};

type Answer = (u8, String, Option<Vec<(u64, String)>>);

fuzz_target!(|said: &[u8]| {
    let limits = Limits {
        message: 300,
        answers: 1000,
        content_out: 500,
        ..Limits::default()
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (mut answers, mut content) = (0, 0);
    let outcome = runtime.block_on(listen::<Answer, _>(
        &"request",
        &b"some content"[..],
        said,
        tokio::io::sink(),
        &limits,
        |event| match event {
            Event::Answer(_) => answers += 1,
            Event::Content(piece) => {
                assert_ne!(piece.len(), 0);
                content += piece.len();
            }
        },
    ));
    assert!(content <= 500 && answers <= 200 && content + 5 * answers <= said.len());
    // Done is said by a frame of its own.
    if matches!(outcome, Outcome::Done) {
        assert!(said.len() >= 5);
    }
});
