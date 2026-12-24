//! How the system looks and which links it opens, from Qt, in a real Qt application (no test harness: Qt wants the main thread). It is
//! needed on Windows and macOS only; Qt's side of it is the same everywhere.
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
    let link = "mailto:ann@example.com?subject=a%20b&cc=joe@example.com";
    // Another start, before it hands over: it has its link, and does not wait for one that never comes.
    assert_eq!(
        my_mail::test_support::link_of_this_start(Some(link)).as_deref(),
        Some(link)
    );
    assert_eq!(my_mail::test_support::link_of_this_start(None), None);
    println!("test a_start_that_hands_over_has_its_link_first ... ok");
    let run = my_mail::test_support::follow_qt(0xffc7_162b, link).expect("Qt runs");
    // Qt's own colour without a system that has one, and not our blue: it was told before anything is drawn.
    let ours = accent(my_mail_core::Appearance::default());
    assert_ne!(accent(run.first), ours, "{run:?}");
    assert_ne!(accent(run.first), accent(run.second), "{run:?}");
    assert_eq!(run.to, ["ann@example.com"]);
    println!("test qt_tells_the_look_and_the_links ... ok");
}
