//! The editor's HTML becomes mail HTML and plain text: fixtures `QTextDocument` wrote
//! (`corpus/qtextdocument.py`), what is expected of each, and the way back into the editor.

// Test helpers outside `#[test]` functions fail by panicking, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use my_mail_compose::{Fragment, MAX_EDITOR_BYTES, PictureSource, TextTooLong};
use my_mail_sanitize::{Policy, sanitize};
use proptest::prelude::*;

fn corpus(kind: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/corpus")
        .join(kind)
}

fn picture(src: &str) -> Option<PictureSource> {
    let id = src.strip_prefix("image://compose/")?;
    Some(PictureSource::Inline(id.to_owned()))
}

fn name(source: &PictureSource) -> String {
    match source {
        PictureSource::Inline(id) => format!("image://compose/{id}"),
        PictureSource::Remote(url) => url.clone(),
    }
}

fn from_editor(html: &str) -> Fragment {
    Fragment::from_editor(html, picture).unwrap().fragment
}

/// What the editor gives for `body`, without the head it writes.
fn typed(body: &str) -> Fragment {
    from_editor(&format!("<html><body style=\"\">{body}</body></html>"))
}

/// Compares with a fixture, or writes it when `UPDATE_EXPECTED` is set.
fn expect(kind: &str, file: &str, actual: &str) {
    let path = corpus(kind).join(file);
    if std::env::var_os("UPDATE_EXPECTED").is_some() {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, actual).unwrap();
    }
    let expected = fs::read_to_string(&path).unwrap_or_else(|error| panic!("{file}: {error}"));
    assert_eq!(actual, expected, "{kind}/{file}");
}

fn fixtures() -> Vec<(String, String)> {
    let mut fixtures = fs::read_dir(corpus("editor"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
            (stem, fs::read_to_string(&path).unwrap())
        })
        .collect::<Vec<_>>();
    fixtures.sort();
    assert!(fixtures.len() >= 15);
    fixtures
}

/// Whoever gets the message sanitises it too, and nothing of it may be lost then.
fn assert_survives_sanitising(fragment: &Fragment) {
    let again = Fragment::from_mail(fragment.html());
    assert_eq!(again.fragment.html(), fragment.html());
    assert_eq!(&again.fragment, fragment);
    assert_eq!(again.pictures_left_out, 0);
    let report = sanitize(fragment.html(), &Policy::default());
    assert!(!report.report().limits.markup);
}

#[test]
fn the_fixtures_become_what_is_expected() {
    for (name_of, html) in fixtures() {
        let fragment = from_editor(&html);
        expect("expected", &format!("{name_of}.html"), fragment.html());
        expect("expected", &format!("{name_of}.txt"), fragment.text());
        assert_survives_sanitising(&fragment);
        for foreign in ["-qt-", "Ubuntu", "class=", "home", "<style"] {
            assert!(!fragment.html().contains(foreign), "{name_of}: {foreign}");
        }
    }
}

#[test]
fn a_text_put_back_in_the_editor_is_the_same_text() {
    for (name_of, html) in fixtures() {
        let fragment = from_editor(&html);
        let file = format!("{name_of}.html");
        expect("loaded", &file, &fragment.for_editor(name));
        if std::env::var_os("UPDATE_EXPECTED").is_some() {
            // `qtextdocument.py --again` comes next.
            continue;
        }
        let again = fs::read_to_string(corpus("again").join(&file)).unwrap();
        assert_eq!(from_editor(&again), fragment, "{name_of}");
    }
}

#[test]
fn an_empty_editor_is_an_empty_text() {
    for html in ["", "<p><br /></p>", "<p> </p><p><br /></p>"] {
        let fragment = typed(html);
        assert!(fragment.is_empty() && fragment.html().is_empty(), "{html}");
    }
    assert!(Fragment::default().is_empty());
    assert!(!typed("<hr />").is_empty());
    assert!(!typed("<p><img src=\"image://compose/a\" /></p>").is_empty());
}

#[test]
fn unknown_pictures_are_left_out_and_counted() {
    let html = "<p>a<img src=\"file:///x.png\" /><img /><img src=\"image://compose/b\" /></p>";
    let converted = Fragment::from_editor(html, picture).unwrap();
    assert_eq!(converted.pictures_left_out, 2);
    let source = PictureSource::Inline("b".to_owned());
    assert_eq!(converted.fragment.pictures(), [source]);
}

#[test]
fn a_text_that_is_too_long_is_refused_whole() {
    let html = "x".repeat(MAX_EDITOR_BYTES + 1);
    assert_eq!(Fragment::from_editor(&html, picture), Err(TextTooLong));
}

#[test]
fn links_keep_only_addresses_a_message_may_have() {
    let fragment = typed(
        "<p><a href=\"javascript:alert(1)\">a</a> <a href=\"example.com\">b</a> \
         <a href=\"mailto:c@example.com\">c@example.com</a></p>",
    );
    assert_eq!(
        fragment.html(),
        "<div>a <a href=\"https://example.com/\">b</a> \
         <a href=\"mailto:c@example.com\">c@example.com</a></div>"
            .replace("<div>", "<p style=\"margin:12px 0\">")
            .replace("</div>", "</p>")
    );
    assert_eq!(fragment.text(), "a b <https://example.com/> c@example.com");
}

#[test]
fn plain_text_keeps_its_lines_and_spaces() {
    let fragment = Fragment::from_text("a <b>\r\n\r\n  c\td\u{202e}\rlast");
    assert_eq!(
        fragment.html(),
        "<div>a &lt;b&gt;</div><div><br></div><div>&nbsp; c &nbsp; &nbsp;d</div><div>last</div>"
    );
    assert_eq!(fragment.text(), "a <b>\n\n  c    d\nlast");
    assert_survives_sanitising(&fragment);
    assert!(Fragment::from_text(" \n").is_empty());
}

#[test]
fn pasted_html_is_reduced_to_what_the_editor_has() {
    let converted = Fragment::from_paste(
        "<style>p{color:red}</style><h2>Title</h2>\
         <p style='font:30px Papyrus;color:#c01c28'>red <span style='background:#1e1e1e;\
         color:#fff'>dark</span></p><img src='https://example.com/a.png'>\
         <img src='cid:x'><script>x()</script><p style='display:none'>hidden</p>\
         <ul><li><p>a</p></li></ul><table><tr><td>one <b>cell</b></td></tr></table>",
    );
    assert_eq!(
        converted.fragment.html(),
        "<p style=\"margin:12px 0\"><b>Title</b></p>\
         <p style=\"margin:12px 0\"><span style=\"color:#c01c28\">red </span>dark</p>\
         <ul style=\"margin-top:0;margin-bottom:0\"><li><p style=\"margin:12px 0\">a</p></li></ul>\
         <div>one <b>cell</b></div>"
    );
    assert_eq!(converted.pictures_left_out, 2);
    assert!(!converted.is_cut);
    assert_survives_sanitising(&converted.fragment);
}

#[test]
fn a_draft_from_another_program_keeps_its_pictures_on_the_web() {
    let html = "<p style='margin:0'>a<img src='https://example.com/a.png' width='4' height='5'>\
                <img src='cid:b%20c'></p>";
    let fragment = Fragment::from_mail(html).fragment;
    assert_eq!(fragment.pictures().len(), 2);
    assert_survives_sanitising(&fragment);
    let loaded = fragment.for_editor(name);
    assert!(loaded.contains("https://example.com/a.png") && loaded.contains("image://compose/b c"));
}

#[test]
fn loose_and_broken_html_is_read() {
    for (html, text) in [
        ("a<p>b</p>c", "a\n\nb\n\nc"),
        ("<ul><li>a</li>loose<li></li></ul>", "- a\n  loose\n-"),
        ("<ol><li><ul><li>x</li></ul></li></ol>", "1. - x"),
        ("<dl><dt>t</dt><dd>d</dd></dl>", "t\nd"),
        (
            "<table><caption>c</caption><tr><td>a</td><td></td><td>b</td></tr></table>",
            "c\na\t\tb",
        ),
        (
            "<blockquote>a<blockquote>b</blockquote></blockquote><blockquote>c</blockquote>",
            "> a\n> > b\n> c",
        ),
        ("<div>a<br></div><div>b<br><br></div>c", "a\nb\n\nc"),
        ("<pre>\n\na\n\nb\n</pre>", "a\n\nb"),
        ("<pre><br>a\n\nb\n\n</pre>c", "\na\n\nb\n\nc"),
        ("<center>a <!-- x --> b</center>", "a b"),
        ("a\u{2028}b", "a\nb"),
        ("<a href='https://example.com/'></a>", ""),
        ("<font color=red size=5>x</font>", "x"),
        ("<ul></ul><table></table>x", "x"),
    ] {
        let fragment = Fragment::from_mail(html).fragment;
        assert_eq!(fragment.text(), text, "{html}");
        assert_survives_sanitising(&fragment);
    }
}

#[test]
fn debug_output_holds_no_text() {
    let shown = format!("{:?}", Fragment::from_text("secret"));
    assert!(shown.contains("text_bytes: 6") && !shown.contains("secret"));
}

fn editor_html() -> impl Strategy<Value = String> {
    let text = "[a-z &;<>\"'\u{a0}é\n\t]{0,8}".prop_map(|text| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('"', "&quot;")
    });
    let run = (text, 0_usize..9).prop_map(|(text, kind)| match kind {
        0 => format!("<span style=\" font-weight:700;\">{text}</span>"),
        1 => format!("<span style=\" color:#ff0000; background-color:#ffff00;\">{text}</span>"),
        2 => format!("<a href=\"https://example.com/{kind}\"><span>{text}</span></a>"),
        3 => "<br />".to_owned(),
        4 => "<img src=\"image://compose/a b\" alt=\"x\" width=\"3\" />".to_owned(),
        5 => format!("<span style=\" font-size:20pt; vertical-align:sub;\">{text}</span>"),
        _ => text,
    });
    let runs = proptest::collection::vec(run, 0..5).prop_map(|runs| runs.concat());
    let block = (runs, 0_usize..10, 0_usize..3).prop_map(|(runs, kind, level)| {
        let side = level * 40;
        let style = format!("margin-top:0px; margin-left:{side}px; margin-right:{side}px;");
        match kind {
            0 => format!("<ul style=\"\"><li style=\"{style}\">{runs}</li></ul>"),
            1 => format!("<ol start=\"4\"><li style=\"color:#00f;\" style=\"{style}\">{runs}</li></ol>"),
            2 => format!("<pre style=\"{style}\">{runs}</pre>"),
            3 => format!("<h2 style=\"{style}\">{runs}</h2>"),
            4 => format!("<table border=\"1\"><tr><td><p style=\"{style}\">{runs}</p></td><td></td></tr></table>"),
            5 => format!("<p align=\"right\" style=\"margin-top:12px; -qt-block-indent:{level};\">{runs}</p>"),
            _ => format!("<p style=\"{style}\">{runs}</p>\n"),
        }
    });
    proptest::collection::vec(block, 0..8).prop_map(|blocks| blocks.concat())
}

proptest! {
    #![proptest_config(ProptestConfig {
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn whatever_is_written_survives_sending_and_opening(html in editor_html()) {
        let fragment = typed(&html);
        assert_survives_sanitising(&fragment);
    }

    #[test]
    fn any_html_gives_a_text_that_is_stable(html in "(<(/?(p|div|b|li|ul|ol|table|tr|td|pre|blockquote|a href=x\\.y|br|h1|center|img src=cid:q|span style='(color:red|white-space:pre|margin:9px 50px|display:none)'))>|[a-z \n&;]{0,4}){0,25}") {
        for fragment in [
            Fragment::from_mail(&html).fragment,
            Fragment::from_paste(&html).fragment,
            typed(&html),
        ] {
            assert_survives_sanitising(&fragment);
        }
    }

    #[test]
    fn plain_text_comes_back(text in "[a-z<&\" ]{0,10}(\n[a-z ]{0,6}[a-z]){0,5}") {
        let fragment = Fragment::from_text(&text);
        let lines = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
        prop_assert_eq!(fragment.text(), lines.trim_end_matches('\n'));
    }
}
