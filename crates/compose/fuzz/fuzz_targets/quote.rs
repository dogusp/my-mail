//! Any original can be quoted, and the draft with it comes apart into the same parts.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_compose::{
    AnswerKind, Body, Fragment, Original, OriginalBody, Quote, SavedBody, link_target,
};
use my_mail_model::Subject;

fuzz_target!(|html: &str| {
    let _ = link_target(html);
    let original = Original {
        from: None,
        sender: None,
        reply_to: Vec::new(),
        to: Vec::new(),
        cc: Vec::new(),
        list_post: None,
        subject: Subject::new("Plans"),
        sent: None,
        message_id: None,
        references: Vec::new(),
        body: OriginalBody::Html(html),
    };
    let quote = Quote::new(&original, AnswerKind::Reply);
    let written = Fragment::from_text("Hello");
    let saved = SavedBody::read(&Body::new(&written, None, Some(&quote)).html);
    assert_eq!(saved.written.fragment.html(), written.html());
    assert_eq!(
        saved.quote.expect("the quote is there").html(),
        quote.html()
    );
    let _ = quote.to_fragment();
});
