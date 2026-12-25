//! The editor's HTML becomes mail HTML and plain text: fixtures `QTextDocument` wrote
//! (`corpus/qtextdocument.py`), what is expected of each, and the way back into the editor.

// Test helpers outside `#[test]` functions fail by panicking, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use my_mail_compose::{
    Body, Fragment, MAX_EDITOR_BYTES, MAX_EDITOR_TAGS, MAX_KEPT_BYTES, PictureSource, Quote,
    SavedBody, TextTooLong,
};
use my_mail_sanitize::{Policy, sanitize};
use proptest::prelude::*;

/// The signature of a PNG file as a picture inside the HTML.
const DATA: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAMAAAAC";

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

/// Each element costs far more memory than its bytes.
#[test]
fn a_text_of_too_many_tags_is_refused_whole() {
    let most = "<br />".repeat(MAX_EDITOR_TAGS);
    assert!(Fragment::from_editor(&most, picture).is_ok());
    let more = format!("{most}<br />");
    assert_eq!(Fragment::from_editor(&more, picture), Err(TextTooLong));
    let kept = Fragment::from_editor_to_keep(&more, picture);
    assert_eq!(kept, Err(TextTooLong));
}

/// Whatever fills it: the limits for what comes from outside are not for what was written here.
#[test]
fn what_is_kept_comes_back_whole_however_many_lines_it_has() {
    let texts = [
        format!("<p>{}end</p>", "a<br />".repeat(600_000)),
        "<pre>a</pre>".repeat(200_100),
    ];
    let quoted = format!("<p>{}the quote</p>", "q<br />".repeat(420_000));
    let quoted = Fragment::from_editor(&quoted, picture).unwrap().fragment;
    for html in texts {
        let kept = Fragment::from_editor_to_keep(&html, picture)
            .unwrap()
            .fragment;
        // With the quote it has more elements than are read of a message from outside.
        let quote = Quote::edited(&quoted);
        let body = Body::new(&kept, None, Some(&quote));
        let read = SavedBody::read_own(&body.html);
        assert!(!read.written.is_cut);
        assert!(read.written.fragment == kept, "{}", &html[..12]);
        assert_eq!(read.quote.as_ref(), Some(&quote));
        // Neither does showing it in the editor, or giving its pictures a width, lose a line.
        let again = kept.with_picture_widths(|_| None);
        assert!(again == kept, "with widths");
    }
}

/// It is kept on this computer, and there again when it is read back.
#[test]
fn a_text_too_long_to_send_can_be_kept() {
    let html = format!("<p>first {} last</p>", "x".repeat(MAX_EDITOR_BYTES));
    let kept = Fragment::from_editor_to_keep(&html, picture)
        .unwrap()
        .fragment;
    let read = SavedBody::read_own(&Body::new(&kept, None, None).html);
    assert!(!read.written.is_cut);
    assert_eq!(read.written.fragment.text().len(), kept.text().len());
    let html = "x".repeat(MAX_KEPT_BYTES + 1);
    assert_eq!(
        Fragment::from_editor_to_keep(&html, picture),
        Err(TextTooLong)
    );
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
         <p style=\"margin:12px 0\">red dark</p>\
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

/// A draft as Outlook for Windows writes it.
const OUTLOOK: &str = "<html><head><style>\
     p.MsoNormal, li.MsoNormal{margin:0cm;margin-bottom:.0001pt;font-size:11.0pt;font-family:\"Calibri\",sans-serif}\
     span.EmailStyle17{color:windowtext} .red{color:red} .red.blue{color:blue} #big{font-size:20pt}\
     .hidden{display:none!important} div.WordSection1 .deep{font-weight:bold}\
     @media print{p{display:none}} p.MsoNormal{color:black}</style></head>\
     <body lang=EN-GB><div class=WordSection1><p class=MsoNormal>one</p>\
     <p class=MsoNormal><span class=EmailStyle17>two</span> <span class=red>three</span></p>\
     <p class=MsoNormal><span class='red blue' id=big>four</span><i class=deep>five</i></p>\
     <div class=hidden style='display:block'>HIDDEN</div></div></body></html>";

#[test]
fn a_draft_from_outlook_looks_the_same_without_its_style_sheet() {
    let expected = "<div>one</div><div>two <span style=\"color:#ff0000\">three</span></div>\
         <div><span style=\"font-size:20pt;color:#0000ff\">four</span><b><i>five</i></b></div>";
    assert_eq!(Fragment::from_mail(OUTLOOK).fragment.html(), expected);
    let written = SavedBody::read(OUTLOOK).written.fragment;
    assert_eq!(written.html(), expected);
    // Pasted, it has the structure only.
    let pasted = Fragment::from_paste(OUTLOOK).fragment;
    assert_eq!(pasted.text(), "one\ntwo three\nfourfive");
    assert!(!pasted.html().contains("style"));
}

#[test]
fn what_the_style_sheet_costs_has_a_limit() {
    // How much is done is counted where it is done (`sheet`); here, what becomes of the text.
    let (mut rules, mut names) = (String::new(), String::new());
    for n in 0..1_500 {
        write!(rules, ".b{n} .c{{color:red}}").unwrap();
        write!(names, "b{n} ").unwrap();
    }
    let page = |count: usize| {
        format!(
            "<style>.a .c.h{{display:none}}{rules}</style><i class='{names}'>names</i>\
             <div class=a>{}<p class='c h'>hidden</p><p class=v>end</p></div>",
            "<p class='c'>x</p>".repeat(count)
        )
    };
    // Below the limit nothing is lost.
    let whole = Fragment::from_mail(&page(100));
    assert!(!whole.is_cut);
    assert_eq!(whole.fragment.text().matches('x').count(), 100);
    assert!(whole.fragment.text().ends_with("end") && !whole.fragment.text().contains("hidden"));
    // Above it, it is said that something may be missing, and still nothing hidden is shown.
    let long = page(20_000);
    let mail = Fragment::from_mail(&long);
    let draft = SavedBody::read(&long).written;
    for read in [&mail, &draft] {
        assert!(read.is_cut);
        assert!(read.fragment.text().ends_with("end"));
        assert!(!read.fragment.text().contains("hidden"));
    }
    // Pasted, it is cut as well, and then only the plain text of the clipboard is taken.
    assert!(Fragment::from_paste(&long).is_cut);
}

/// They may be of two people.
#[test]
fn two_quotes_side_by_side_stay_two() {
    let quotes = "<blockquote>one</blockquote><blockquote>two</blockquote>";
    for html in [
        quotes.to_owned(),
        // What a test with random input found: read once they were two, read again one.
        format!("<ul>{quotes}</ul>"),
        format!("<ul><li>{quotes}</li></ul>"),
        format!("<blockquote>{quotes}</blockquote>"),
        format!("<table><tr><td>{quotes}</td></tr></table>"),
    ] {
        let around = html.matches("<blockquote>").count();
        for fragment in [Fragment::from_mail(&html), Fragment::from_paste(&html)] {
            let fragment = fragment.fragment;
            assert_eq!(
                fragment.html().matches("<blockquote").count(),
                around,
                "{html}"
            );
            assert_survives_sanitising(&fragment);
            let body = Body::new(&fragment, None, None).html;
            assert_eq!(SavedBody::read(&body).written.fragment, fragment);
        }
    }
}

#[test]
fn preformatted_text_with_very_many_lines_is_cut() {
    let html = |lines: usize| format!("<pre>{}</pre><p>end</p>", "a\n".repeat(lines));
    let whole = Fragment::from_mail(&html(100_000));
    assert!(!whole.is_cut && whole.fragment.text().ends_with("end"));
    let long = Fragment::from_mail(&html(300_000));
    assert!(long.is_cut && long.fragment.text().lines().count() < 201_000);
}

#[test]
fn indentation_is_on_an_element_whose_margin_word_reads() {
    let fragment = typed("<p style=\"margin:0; -qt-block-indent:2;\">x</p>");
    assert_eq!(
        fragment.html(),
        "<p style=\"margin:0;margin-left:80px\">x</p>"
    );
}

#[test]
fn a_table_has_its_font_on_every_cell() {
    let html = Fragment::from_mail("<table><tr><td>a<td>b</table>").fragment;
    let font = "style=\"font-family:Arial,Helvetica,sans-serif;font-size:11pt\"";
    assert_eq!(html.html().matches(font).count(), 2);
    assert!(!html.for_editor(name).contains("Arial"));
    assert_survives_sanitising(&html);
}

#[test]
fn a_picture_gets_the_width_it_has() {
    let fragment = Fragment::from_mail(
        "<img src='cid:small'><img src='cid:photo'><img src='cid:unknown'><img src='cid:set' width=50>",
    )
    .fragment;
    let sized = fragment.with_picture_widths(|picture| match picture {
        PictureSource::Inline(id) if id == "small" => Some(100),
        PictureSource::Inline(id) if id == "photo" => Some(4000),
        PictureSource::Inline(id) if id == "set" => Some(300),
        _ => None,
    });
    for width in ["width=\"100\"", "width=\"640\"", "width=\"50\""] {
        assert!(sized.html().contains(width), "{width}: {}", sized.html());
    }
    assert_eq!(sized.html().matches(" width=").count(), 3);
    assert_eq!(sized.pictures(), fragment.pictures());
}

#[test]
fn a_picture_inside_the_html_becomes_a_part() {
    let html = format!("<img src='{DATA}' alt=dot><img src='{DATA}'>");
    let converted = Fragment::from_mail(&html);
    assert_eq!(converted.pictures_left_out, 0);
    let [picture] = converted.embedded.as_slice() else {
        panic!("{converted:?}");
    };
    assert_eq!(picture.media_type, "image/png");
    assert!(picture.bytes.starts_with(b"\x89PNG"));
    let source = PictureSource::Inline(picture.content_id.clone());
    assert_eq!(converted.fragment.pictures(), [source]);
    assert!(!converted.fragment.html().contains("data:"));
    assert_eq!(Fragment::from_paste(&html).embedded, []);
    assert!(!format!("{picture:?}").contains(&picture.content_id));
    let saved = SavedBody::read(&html);
    assert_eq!(saved.embedded.len(), 1);
    assert_eq!(saved.written.pictures_left_out, 0);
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
fn the_setting_of_a_list_items_first_line_is_its_own() {
    for html in [
        "<ul><center>&</center><br>",
        "<ul><li><center>a</center>b</li></ul>",
        "<ul><li><div dir=rtl>a</div><div>b</div></li></ul>",
        "<ol><li><p align=right style='margin:0'>a</p><ul><li>b</li></ul></li></ol>",
    ] {
        for fragment in [
            Fragment::from_mail(html).fragment,
            Fragment::from_paste(html).fragment,
            typed(html),
        ] {
            assert_survives_sanitising(&fragment);
        }
    }
    // Alone it stays on the item, so that the bullet goes with it.
    let alone = Fragment::from_mail("<ul><li align=center>a</li></ul>").fragment;
    assert!(alone.html().contains("<li align=\"center\">a</li>"));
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
