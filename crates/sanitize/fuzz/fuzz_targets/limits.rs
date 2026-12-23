//! Any text under small limits of any size: nothing panics, and the limits hold.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_sanitize::{Limits, Policy, RemoteContent, sanitize};

fuzz_target!(|input: ([u8; 6], &str)| {
    let ([input_bytes, output, elements, depth, css, data], html) = input;
    let limits = Limits {
        max_input_bytes: usize::from(input_bytes) * 8,
        max_output_bytes: usize::from(output),
        max_elements: usize::from(elements),
        max_depth: usize::from(depth % 16),
        max_css_bytes: usize::from(css),
        max_data_image_bytes: usize::from(data),
        ..Limits::default()
    };
    let policy = Policy {
        remote_content: RemoteContent::Allow,
        limits,
        ..Policy::default()
    };
    let result = sanitize(html, &policy);
    let body = result.body();
    let end_tags = body.matches("</").count();
    assert!(body.matches('<').count() - end_tags <= limits.max_elements + 1);
    // The container and the end tags of what was open come on top.
    let extra =
        "<my-mail-body></my-mail-body>".len() + (limits.max_depth + 1) * "</blockquote>".len();
    assert!(
        body.len() <= limits.max_output_bytes * 2 + extra,
        "{} bytes",
        body.len()
    );
    assert!(result.css().len() <= limits.max_css_bytes);
});
