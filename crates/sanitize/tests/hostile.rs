//! Hostile messages: published ways to get a script, a request or a false interface past a
//! sanitiser, written as fixtures of our own. Every line of `corpus/hostile/*.txt` is one message
//! (`\n`, `\t`, `\0` and `\\` stand for those characters; lines that start with `##` are comments).
//! Each must give a safe and stable result; the tests below say what some of them become.

mod common;

use common::{check, check_with};
use my_mail_sanitize::{LimitsReached, Policy, sanitize};

fn body(html: &str) -> String {
    let result = check_with(html, &Policy::default());
    result
        .body()
        .strip_prefix("<my-mail-body>")
        .and_then(|body| body.strip_suffix("</my-mail-body>"))
        .unwrap_or(result.body())
        .to_owned()
}

fn lines(corpus: &str) -> impl Iterator<Item = String> {
    corpus
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with("##"))
        .map(|line| {
            // A private character holds the place of a backslash meanwhile.
            line.replace("\\\\", "\u{e000}")
                .replace("\\n", "\n")
                .replace("\\t", "\t")
                .replace("\\0", "\0")
                .replace('\u{e000}', "\\")
        })
}

#[test]
fn every_hostile_message_becomes_safe() {
    let corpus = [
        include_str!("corpus/hostile/scripts.txt"),
        include_str!("corpus/hostile/mutation.txt"),
        include_str!("corpus/hostile/remote.txt"),
        include_str!("corpus/hostile/style.txt"),
    ];
    let mut count = 0;
    for message in corpus.into_iter().flat_map(lines) {
        check(&message);
        // The real result, not the text that is left when markup does not settle.
        let limits = sanitize(&message, &Policy::default()).report().limits;
        assert_eq!(limits, LimitsReached::default(), "{message}");
        // The same in other places the parser treats differently.
        for (before, after) in [
            ("<table><tr><td>", "</table>"),
            ("<table>", "</table>"),
            ("<select>", "</select>"),
            ("<svg>", "</svg>"),
            ("<math><mtext>", "</math>"),
            ("<svg><foreignObject>", "</svg>"),
            ("<p><a href=https://example.com><b>", "</b></a></p>"),
            ("<noscript>", "</noscript>"),
            ("<!--", "-->"),
            ("<div title=\"", "\">"),
            ("<style>", "</style>"),
        ] {
            check(&format!("{before}{message}{after}<p>end"));
        }
        count += 1;
    }
    assert!(count > 150, "{count}");
}

#[test]
fn remote_messages_make_no_request_when_blocked_and_are_counted() {
    for message in lines(include_str!("corpus/hostile/remote.txt")) {
        let result = check_with(&message, &Policy::default());
        assert!(result.report().remote.any(), "not counted: {message}");
        assert!(
            !result.html().contains("//"),
            "{message}: {}",
            result.html()
        );
    }
}

#[test]
fn scripts_leave_nothing_behind() {
    for (html, left) in [
        ("a<script>alert(1)</script>b", "ab"),
        ("<img src=x onerror=alert(1)>", "<img>"),
        ("<svg/onload=alert(1)>", ""),
        (
            "<svg><style><img src=x onerror=alert(1)></style></svg>x",
            "<img>x",
        ),
        ("<a href=javascript:alert(1)>x</a>", "<a>x</a>"),
        ("<iframe srcdoc='<script>alert(1)</script>'></iframe>x", "x"),
        (
            "<form action=https://example.com><input name=p><button>Log in</button></form>",
            "Log in",
        ),
        ("<template><img src=x></template>x", "x"),
        ("<p>a<noscript><b>b</b></noscript></p>", "<p>a<b>b</b></p>"),
        (
            "<details open ontoggle=alert(1)><summary>a</summary>b</details>",
            "ab",
        ),
        ("<bdo dir=rtl>moc.elpmaxe</bdo>", "moc.elpmaxe"),
        (
            "<!--[if mso]><p>a</p><![endif]--><![if !mso]><p>b</p><![endif]>",
            "<p>b</p>",
        ),
    ] {
        assert_eq!(body(html), left, "{html}");
    }
}

#[test]
fn nothing_can_be_laid_over_the_message_or_take_our_names() {
    assert_eq!(
        body("<div style='position:fixed;top:0;left:0;z-index:999;width:100%;color:red'>x</div>"),
        "<div style=\"width:100%;color:red\">x</div>"
    );
    assert_eq!(
        body(
            "<p id=my-mail-body class='a MY-MAIL-x b'><a name=my-mail-y href=#my-mail-z>x</a></p>"
        ),
        "<p class=\"a b\"><a>x</a></p>"
    );
    assert_eq!(body("x<my-mail-body class=a>y</my-mail-body>"), "xy");
    assert_eq!(
        body("<p role=alert aria-label='Update now' aria-hidden=true tabindex=0>x</p>"),
        "<p aria-hidden=\"true\">x</p>"
    );
    assert_eq!(
        body("<table role=presentation aria-hidden=no><td>x"),
        "<table role=\"presentation\"><tbody><tr><td>x</td></tr></tbody></table>"
    );
    // A style sheet cannot end the page's `<style>` and reach what is around it.
    let result = check_with(
        "<style>p{color:red}}body{margin:0}@media{}</style>",
        &Policy::default(),
    );
    assert_eq!(result.css(), "p{color:red}");
}

#[test]
fn a_message_written_like_our_result_gets_nothing_extra() {
    let html = "<style>p{position:fixed;color:red}</style>\
        <my-mail-body onclick=x style='position:fixed;color:red'><script>1</script><p>x</my-mail-body>";
    let result = sanitize(html, &Policy::default());
    assert_eq!(
        result.body(),
        "<my-mail-body style=\"color:red\"><p>x</p></my-mail-body>"
    );
    assert_eq!(result.css(), "p{color:red}");
}

#[test]
fn text_that_looks_like_markup_stays_text() {
    assert_eq!(
        body("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "&lt;script&gt;alert(1)&lt;/script&gt;"
    );
    assert_eq!(
        body("a & b &amp;amp; &copy; &nbsp;<p title='x'>&#13;&#10;\0\u{202e}x"),
        "a &amp; b &amp;amp; © &nbsp;<p>\n\nx</p>"
    );
    assert_eq!(
        body("<img alt='\"><script>alert(1)</script>'>"),
        "<img alt=\"&quot;&gt;&lt;script&gt;alert(1)&lt;/script&gt;\">"
    );
    assert_eq!(body("<pre>\n\n\n a</pre>"), "<pre> a</pre>");
}
