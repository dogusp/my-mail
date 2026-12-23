//! Checking spelling while a mail is written, on real texts in the application's engine: the marks, the
//! menu, undo and what is sent (`Spelling`, `app/shims/spelling.cpp`). The QML tests have only a
//! stand-in for it; the dictionaries are the small ones of `crates/spell`.
//!
//! No test harness: Qt wants the main thread.

// The test reports like a test.
#![allow(clippy::print_stdout, clippy::expect_used)]

fn main() {
    let dictionaries = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crates/spell/tests/dictionaries"
    );
    // SAFETY: nothing else runs in this process yet.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("QT_QPA_PLATFORM", "offscreen");
        std::env::set_var("QT_FORCE_STDERR_LOGGING", "1");
        std::env::set_var("DICPATH", dictionaries);
        std::env::set_var("XDG_DATA_DIRS", dictionaries);
        std::env::set_var("LANGUAGE", "tr_TR:en_US");
    }
    let run = my_mail::test_support::run_secured_qml(
        include_str!("spelling.qml"),
        "qrc:/my-mail-tests/spelling.qml",
    )
    .expect("Qt starts");
    assert_eq!(run.exit_code, 0, "the checks that failed are printed above");
    println!("test what_is_misspelt_is_marked_and_nothing_else_changes ... ok");
}
