//! What the editor does to a text (`Editor`, `app/shims/editor.cpp`), on a real `RichTextArea` in the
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
        include_str!("editor.qml"),
        "qrc:/my-mail-tests/editor.qml",
    )
    .expect("Qt starts");
    assert_eq!(run.exit_code, 0, "the checks that failed are printed above");
    println!("test what_the_editor_does_to_a_text ... ok");
}
