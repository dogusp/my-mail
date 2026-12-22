//! Any text a browser hands over is read, and nothing in the result can break a line or a header.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_compose::{MAX_MAIL_LINK_RECIPIENTS, MailLink};

fuzz_target!(|text: &str| {
    for text in [text.to_owned(), format!("mailto:{text}")] {
        let Ok(link) = MailLink::parse(&text) else {
            continue;
        };
        assert!(!link.subject.chars().any(char::is_control));
        assert!(!link.body.contains(['\r', '\0']));
        assert!(link.to.len() + link.cc.len() + link.bcc.len() <= MAX_MAIL_LINK_RECIPIENTS);
        for recipient in link.to.iter().chain(&link.cc).chain(&link.bcc) {
            assert!(!recipient.to_string().chars().any(char::is_control));
        }
    }
});
