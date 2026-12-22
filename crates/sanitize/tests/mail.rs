//! Ordinary mail: what the programs people write mail with really produce (made up, with
//! example addresses only). It must stay readable, and what was found in it must be right.

mod common;

use common::check_with;
use my_mail_sanitize::{LimitsReached, Policy, RemoteFound, Sanitized};

const OUTLOOK: &str = include_str!("corpus/mail/outlook.html");
const GMAIL: &str = include_str!("corpus/mail/gmail.html");
const NEWSLETTER: &str = include_str!("corpus/mail/newsletter.html");

#[track_caller]
fn contains(result: &Sanitized, parts: &[&str]) {
    for part in parts {
        assert!(
            result.html().contains(part),
            "{part} is not in {}",
            result.html()
        );
    }
}

#[test]
fn a_message_from_outlook() {
    let result = check_with(OUTLOOK, &Policy::default());
    contains(
        &result,
        &[
            "p.MsoNormal, li.MsoNormal, div.MsoNormal{margin:0in;font-size:11pt;font-family:\"Aptos\", sans-serif}",
            "a:link, span.MsoHyperlink{color:#467886;text-decoration:underline}",
            "ol{margin-bottom:0in}",
            "<my-mail-body lang=\"EN-GB\" style=\"word-wrap:break-word\">",
            "<p class=\"MsoNormal\">Hi Priya,</p>",
            "<p class=\"MsoNormal\">&nbsp;</p>",
            "style=\"text-indent:-0.25in\"",
            "font:7pt &quot;Times New Roman&quot;",
            "<table class=\"MsoTableGrid\" border=\"1\" cellspacing=\"0\" cellpadding=\"0\" style=\"border-collapse:collapse;border:none\">\n<tbody>",
            "border:solid windowtext 1pt;border-left:none;padding:0in 5.4pt 0in 5.4pt",
            "src=\"my-mail-cid:image001.png@01DA0000.00000000\" alt=\"A logo\"",
        ],
    );
    let report = result.report();
    assert_eq!(report.remote, RemoteFound::default());
    assert_eq!(report.inline_parts, ["image001.png@01DA0000.00000000"]);
    assert_eq!(report.limits, LimitsReached::default());
    let targets: Vec<_> = report.links.iter().map(|link| &*link.target).collect();
    assert_eq!(
        targets,
        ["https://example.com/plan", "mailto:sam@example.com"]
    );
    assert!(report.links.iter().all(|link| link.claims.is_none()));
    for gone in [
        "o:p",
        "mso-",
        "@page",
        "@font-face",
        "WordSection1{",
        "behavior",
    ] {
        assert!(!result.html().contains(gone), "{gone}");
    }
}

#[test]
fn a_reply_from_gmail() {
    let result = check_with(GMAIL, &Policy::default());
    contains(
        &result,
        &[
            "<div dir=\"ltr\">Sounds good, see you then.<div><br></div>",
            "<br clear=\"all\">",
            "<blockquote class=\"gmail_quote\" style=\"margin:0px 0px 0px 0.8ex;border-left:1px solid rgb(204, 204, 204);padding-left:1ex\">",
            ">-- \nPriya</pre>",
        ],
    );
    let report = result.report();
    assert!(!report.sets_colours);
    assert_eq!(report.inline_parts, ["ii_abc123"]);
    assert!(!report.remote.any());
}

#[test]
fn a_newsletter_with_its_pictures_blocked() {
    let result = check_with(NEWSLETTER, &Policy::default());
    contains(
        &result,
        &[
            "my-mail-body, table, td, a{-webkit-text-size-adjust:100%}",
            "my-mail-body{margin:0 !important;padding:0 !important;width:100% !important}",
            ".button:hover{background-color:#0a5fd0 !important}",
            "@media only all and (max-width: 600px){.container{width:100% !important}.column{display:block !important;width:100% !important}}",
            "<my-mail-body class=\"body\" lang=\"en\" style=\"background-color:#f4f4f4;color:#333333;margin:0;padding:0;background-color:#f4f4f4\">",
            "background:#ffffff none no-repeat center top",
            "<img width=\"180\" height=\"40\" alt=\"The weekly example\" style=\"display:block\">",
            "background:linear-gradient(90deg, #1a73e8, #0a5fd0)",
            "letter-spacing:-0.02em",
            "font:16px / 24px &quot;Example Sans&quot;, Helvetica, Arial, sans-serif",
        ],
    );
    assert!(!result.html().contains("images.example.com"));
    assert!(!result.html().contains("fonts.example.com"));
    assert!(!result.css().contains("prefers-color-scheme"));
    let report = result.report();
    assert!(report.sets_colours);
    // Two backgrounds, the logo and the line; the style sheet and its import.
    assert_eq!(
        report.remote,
        RemoteFound {
            pictures: 4,
            tracking_pixels: 1,
            other: 2
        }
    );
    let claims: Vec<_> = report
        .links
        .iter()
        .map(|link| (&*link.text, link.claims.as_deref()))
        .collect();
    assert_eq!(
        claims,
        [
            ("The weekly example", None),
            ("www.example.com", Some("www.example.com")),
            ("Read more", None),
        ]
    );
}

#[test]
fn a_newsletter_with_its_pictures_shown() {
    let result = check_with(NEWSLETTER, &Policy::allowing_remote_pictures());
    contains(
        &result,
        &[
            "background=\"https://images.example.com/texture.png\"",
            "url(&quot;https://images.example.com/header.png&quot;)",
            "<img src=\"https://images.example.com/logo.png\" width=\"180\"",
            "line.gif",
        ],
    );
    // The tracking pixel and the fonts stay out.
    assert!(!result.html().contains("wf/open"));
    assert!(!result.html().contains("fonts.example.com"));
    assert!(!result.html().contains("2x"));
    assert_eq!(
        result.report().remote,
        RemoteFound {
            pictures: 4,
            tracking_pixels: 1,
            other: 2
        }
    );
}

#[test]
fn pixels_are_told_from_small_pictures() {
    let found = |attributes: &str| {
        let html = format!(
            "<style>.t{{width:1px;height:1px}}.u{{width:1px}}#i{{height:0}}.w{{width:9px;height:9px}}</style>\
             <img src=https://example.com/a.gif {attributes}>"
        );
        let remote = check_with(&html, &Policy::default()).report().remote;
        (remote.pictures, remote.tracking_pixels)
    };
    for pixel in [
        "width=1 height=1",
        "width=0 height=20",
        "height=1",
        "width=1px",
        "width=\" 1\"",
        "style='width:1px;height:1px'",
        "style='display:none' width=100",
        "hidden",
        "style='opacity:0'",
        "class=t",
        "class=u id=i",
        "width=100 height=100 style='max-width:0'",
        "width=100 height=100 style='max-width:1px;max-height:1px'",
    ] {
        assert_eq!(found(pixel), (0, 1), "{pixel}");
    }
    for picture in [
        "",
        "width=600 height=1",
        "width=1 height=20",
        "width=2 height=2",
        "width=1%",
        "class=w",
        "class=t style='width:100px;height:9px'",
        "width=x",
        "width=1 height=1 style='width:100px;height:50px'",
    ] {
        assert_eq!(found(picture), (1, 0), "{picture}");
    }
}

#[test]
fn a_message_without_markup_or_content() {
    for (html, body) in [
        ("", ""),
        ("   \n", ""),
        ("just text", "just text"),
        ("<html><head></head></html>", ""),
        ("<html lang=tr dir=RTL>x", "x"),
        ("<style>p{}</style>", ""),
    ] {
        let result = check_with(html, &Policy::default());
        let inside = result.body().split_once('>').unwrap().1;
        assert_eq!(inside, format!("{body}</my-mail-body>"), "{html}");
        assert_eq!(result.css(), "");
        assert!(!format!("{result:?}").contains("just text"));
    }
    let result = check_with("<html lang=tr dir=RTL><body lang=en>x", &Policy::default());
    assert_eq!(
        result.body(),
        "<my-mail-body lang=\"en\" dir=\"rtl\">x</my-mail-body>"
    );
}

#[test]
fn a_link_text_is_what_is_read() {
    let result = check_with(
        "<a href=https://example.net/><b>https://</b>bank.<span>example</span>.com</a>\
         <a href=https://example.net/><img alt='www.example.com'></a>\
         <a href=https://example.net/>one<br>two</a><a href=#x>in the message</a><a>none</a>",
        &Policy::default(),
    );
    let links = &result.report().links;
    assert_eq!(links.len(), 3);
    assert_eq!(links[0].claims.as_deref(), Some("bank.example.com"));
    assert_eq!(links[1].claims.as_deref(), Some("www.example.com"));
    assert_eq!(links[2].text, "one two");
    assert!(
        result
            .body()
            .contains("<a href=\"https://example.net/\" rel=\"noopener noreferrer\">")
    );
    assert!(result.body().contains("<a href=\"#x\">"));
}

#[test]
fn a_variant_for_narrow_windows_keeps_its_pictures() {
    let html = "<div class=m style='display:none'><img src=https://example.com/a.png></div>";
    let shown = |css: &str| {
        let html = format!("<style>{css}</style>{html}");
        let result = check_with(&html, &Policy::allowing_remote_pictures());
        let remote = result.report().remote;
        assert_eq!(result.body().contains("a.png"), remote.pictures == 1);
        (remote.pictures, remote.tracking_pixels)
    };
    assert_eq!(shown(""), (0, 1));
    assert_eq!(
        shown("@media (max-width:600px){.m{display:none!important}}"),
        (0, 1)
    );
    assert_eq!(
        shown("@media (max-width:600px){.m{display:block!important}}"),
        (1, 0)
    );
}

#[test]
fn a_link_claims_what_is_seen_in_it() {
    let claims = |inside: &str| {
        let html =
            format!("<style>.h{{display:none}}</style><a href=https://example.net/>{inside}</a>");
        let result = check_with(&html, &Policy::default());
        result.report().links[0].claims.clone()
    };
    for inside in [
        "example<span style='display:none'> x</span>.com",
        "example<span style='font-size:0'> x</span>.com",
        "example<span style='visibility:hidden'> x</span>.com",
        "example<span class=h> x</span>.com",
        "example<span hidden> x</span>.com",
        "example<img alt=x width=1 height=1 src=cid:a>.com",
        "example<div style='display:inline'>.com</div>",
        "<span style='visibility:hidden'><b style='visibility:visible'>example.com</b></span>",
        "<div style='font-size:0'>\n<p style='font-size:12px'>example.com</p></div>",
        "example.com<br>Log in",
        "<div>example.com</div><div>Log in</div>",
        "Go<b style='display:block'>example.com</b>",
        "<table><td>example.com<td>Log in</table>",
        "now<img alt='example.com' src=cid:a>now",
        "<span style='display:none'>example.com</span> Log in",
    ] {
        assert_eq!(claims(inside).as_deref(), Some("example.com"), "{inside}");
    }
    // Words of two blocks are not one word.
    assert_eq!(
        claims("<div>Read our story.</div><div>In this issue</div>"),
        None
    );
    assert_eq!(claims("Read our story.<br>In\nthis issue"), None);
}

#[test]
fn links_in_a_link_are_reported_with_their_own_text() {
    let result = check_with(
        "<a href=https://example.net/>one <table><tr><td><a href=https://example.org/>two</a></td></tr></table> three</a>",
        &Policy::default(),
    );
    let links: Vec<_> = result
        .report()
        .links
        .iter()
        .map(|l| (&*l.target, &*l.text))
        .collect();
    assert_eq!(
        links,
        [
            ("https://example.net/", "one three"),
            ("https://example.org/", "two")
        ]
    );
}
