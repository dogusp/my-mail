//! Limits: messages built to be expensive are cut where they become so, and the result says why.
//! A cost that grows faster than the message would make these tests take hours; the benchmark
//! (`benches/sanitize.rs`) measures the same shapes.

mod common;
#[path = "common/shapes.rs"]
mod shapes;

use std::time::{Duration, Instant};

use common::{check_any, check_with};
use my_mail_sanitize::{Limits, LimitsReached, Policy, sanitize};

fn policy(change: impl FnOnce(&mut Limits)) -> Policy {
    let mut policy = Policy::default();
    change(&mut policy.limits);
    policy
}

#[test]
fn a_long_message_is_cut_at_a_character() {
    let policy = policy(|limits| limits.max_input_bytes = 7);
    let result = sanitize("<p>aéé", &policy);
    assert_eq!(result.body(), "<my-mail-body><p>aé</p></my-mail-body>");
    assert!(result.report().limits.input);
    let result = sanitize("<p>aé", &policy);
    assert_eq!(result.report().limits, LimitsReached::default());
    let result = sanitize("<p>aaéé", &policy);
    assert!(result.report().limits.input);
    assert!(result.report().limits.text_is_missing());
}

#[test]
fn the_result_is_cut_and_closed() {
    let policy = policy(|limits| limits.max_output_bytes = 60);
    let result = check_with(
        &format!("<div><b>{}</b><p>never", "&lt;".repeat(100)),
        &policy,
    );
    assert!(result.report().limits.output);
    assert!(
        result.body().ends_with("&lt;</b></div></my-mail-body>"),
        "{}",
        result.body()
    );
    // An end tag for each open element is all that comes on top.
    assert!(result.body().len() < 100);
    let result = check_with(
        &format!("<p>a</p><p title={0} class={0}>b", "x".repeat(100)),
        &policy,
    );
    assert_eq!(result.body(), "<my-mail-body><p>a</p></my-mail-body>");
    let result = check_with(&format!("<body class={}>b", "x".repeat(100)), &policy);
    assert_eq!(result.body(), "<my-mail-body>b</my-mail-body>");
    assert!(result.report().limits.output);
}

#[test]
fn elements_are_counted_and_the_rest_left_out() {
    let policy = policy(|limits| limits.max_elements = 3);
    let result = check_with(&"<p>x</p>".repeat(10), &policy);
    assert_eq!(
        result.body(),
        format!("<my-mail-body>{}</my-mail-body>", "<p>x</p>".repeat(3))
    );
    assert!(result.report().limits.elements);
}

#[test]
fn deep_nesting_loses_its_markup_and_keeps_its_text() {
    let policy = policy(|limits| limits.max_depth = 3);
    let result = check_with("<div><div><div><div><i>a<br>b</i></div>c", &policy);
    assert_eq!(
        result.body(),
        "<my-mail-body><div><div><div>a<br>bc</div></div></div></my-mail-body>"
    );
    assert!(result.report().limits.depth);
    assert!(!result.report().limits.text_is_missing());
    for deep in [
        "<div>",
        "<b>",
        "<table><td>",
        "<blockquote><p>",
        "<ul><li>",
        "<font><a>",
        "<svg><g>",
        "<a href=https://example.com>",
        "<span><table>",
        "<select><option>",
        "<button>",
        "<object>",
        "<template>",
        "<math><mi>",
    ] {
        let result = check_with(&format!("{}end", deep.repeat(5_000)), &Policy::default());
        assert!(!result.report().limits.markup, "{deep}");
    }
}

#[test]
fn large_style_sheets_are_cut() {
    let policy = policy(|limits| limits.max_css_bytes = 20);
    let result = check_with("<style>p{color:red}q{color:red}</style>", &policy);
    assert_eq!(result.css(), "p{color:red}");
    assert!(result.report().limits.css);
}

#[test]
fn expensive_messages_are_finished() {
    // Lower limits than the default: a debug build is slow, and the shapes reach them all the same.
    let policy = policy(|limits| limits.max_elements = 5_000);
    for (name, html) in shapes::expensive(50_000) {
        for html in [
            html.clone(),
            format!("<table><td>{html}"),
            format!("<svg>{html}"),
        ] {
            // Some of them are shown as text, which must be as safe and stable.
            let start = Instant::now();
            check_any(&html, &policy);
            assert!(start.elapsed() < Duration::from_secs(60), "{name}");
        }
    }
}

#[test]
fn a_hostile_message_of_the_largest_size_is_finished() {
    // The steps are bounded, so the time is; this would take minutes if a bound were lost.
    let end_tags = format!(
        "{}{}",
        "<span>".repeat(520),
        "</b></li></x>".repeat(600_000)
    );
    let start = Instant::now();
    let result = sanitize(&end_tags, &Policy::default());
    assert!(!result.report().limits.markup);
    let pairs = format!("{}{}", "<span>".repeat(520), "<p></p>x".repeat(900_000));
    let result = sanitize(&pairs, &Policy::default());
    assert!(result.report().limits.markup);
    assert!(result.body().starts_with("<my-mail-body>x<br>x<br>"));
    assert!(start.elapsed() < Duration::from_secs(120));
}
