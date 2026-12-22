//! The look of a plain-text body (`BodyText`, `app/shims/body_text.cpp`), on a real document in the
//! application's engine. The QML tests have only a stand-in for it.
//!
//! No test harness: Qt wants the main thread.

// The test reports like a test.
#![allow(clippy::print_stdout, clippy::expect_used)]

fn main() {
    // SAFETY: nothing else runs in this process yet.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        std::env::set_var("QT_FORCE_STDERR_LOGGING", "1");
    }
    let run = my_mail::test_support::run_secured_qml(
        include_str!("body_text.qml"),
        "qrc:/my-mail-tests/body_text.qml",
    )
    .expect("Qt starts");
    assert_eq!(
        run.exit_code, 0,
        "the checks that failed are printed above (a bit each; a QML error is 1)"
    );
    println!("test the_look_of_a_plain_text_body ... ok");
}
