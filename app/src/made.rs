//! What the application itself makes in my-mail's folder for data, beside what the core does.

use my_mail_system::ours::Kind;

use crate::bridge::spelling::is_words;

my_mail_system::ours! {
    /// What is made there.
    pub(crate) enum InData {
        /// The words the user added.
        Spelling = "spelling", Kind::Folder(is_words);
        /// What Qt's engine for messages keeps to start faster, on Windows.
        Engine = "QtWebEngine", Kind::Everything;
    }
}
