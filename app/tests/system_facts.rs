//! How the system looks, from Qt, in a real Qt application (no test harness: Qt wants the main thread). The
//! application does this on Windows and macOS only; Qt's side of it is the same everywhere.
//!
//! What Qt says of the network depends on the computer the test runs on, so only its meaning is tested, in
//! `src/system_facts.rs` and in the core.

// A test that cannot go on fails.
#![allow(clippy::expect_used)]
#![allow(clippy::print_stdout)] // It reports like a test.

fn main() {
    // SAFETY: nothing else runs in this process yet.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
    }
    let accent = |look: my_mail_core::Appearance| look.accent.accent.to_string();
    let (first, second) = my_mail::test_support::follow_qt(0xffc7_162b).expect("Qt runs");
    // Qt's own colour without a system that has one, and not our blue: it was told before anything is drawn.
    let ours = accent(my_mail_core::Appearance::default());
    assert_ne!(accent(first), ours, "{first:?}");
    assert_ne!(accent(first), accent(second), "{second:?}");
    println!("test the_look_follows_qt ... ok");
}
