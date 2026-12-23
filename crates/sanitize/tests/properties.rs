//! Properties of the result for any input, over random markup made of the pieces that matter.

// Helpers outside #[test] functions may unwrap too: a failure there is a failing test.
#![allow(clippy::unwrap_used)]

mod common;

use std::fmt::Write as _;

use common::check;
use proptest::prelude::*;

fn tag() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "a",
        "b",
        "i",
        "font",
        "nobr",
        "p",
        "div",
        "span",
        "center",
        "blockquote",
        "pre",
        "h1",
        "h2",
        "ul",
        "li",
        "dl",
        "dt",
        "dd",
        "table",
        "caption",
        "colgroup",
        "col",
        "thead",
        "tbody",
        "tr",
        "td",
        "th",
        "ruby",
        "rt",
        "rp",
        "br",
        "hr",
        "img",
        "image",
        "form",
        "button",
        "input",
        "select",
        "option",
        "optgroup",
        "textarea",
        "title",
        "style",
        "script",
        "noscript",
        "iframe",
        "object",
        "applet",
        "marquee",
        "template",
        "svg",
        "math",
        "mi",
        "mtext",
        "mglyph",
        "annotation-xml",
        "foreignObject",
        "desc",
        "main",
        "details",
        "summary",
        "body",
        "html",
        "head",
        "frameset",
        "plaintext",
        "xmp",
        "listing",
        "my-mail-body",
        "o:p",
        "bdo",
        "menu",
        "marquee",
    ])
}

fn attribute() -> impl Strategy<Value = String> {
    let name = prop::sample::select(vec![
        "href",
        "src",
        "srcset",
        "style",
        "class",
        "id",
        "name",
        "background",
        "bgcolor",
        "color",
        "width",
        "height",
        "onclick",
        "title",
        "alt",
        "media",
        "type",
        "rel",
        "encoding",
        "dir",
        "role",
        "aria-hidden",
        "xlink:href",
        "hidden",
    ]);
    let value = prop_oneof![
        prop::sample::select(vec![
            "https://example.com/a",
            "//example.com/a",
            "http://example.com/a.png",
            "cid:a@b",
            "my-mail-cid:x",
            "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAMAAAAC",
            "data:text/html,x",
            "javascript:alert(1)",
            "mailto:a@example.com?subject=x&attach=y",
            "mailto:////////////////////////x",
            "mailto://example.com//x",
            "https:////example.com//..//x",
            "HTTP:example.com\\\\x",
            "until-found",
            "display:none",
            "opacity:0;height:0",
            "#a",
            "#my-mail-x",
            "my-mail-x y",
            "1",
            "0",
            "text/html",
            "text/css",
            "screen",
            "print",
            "rtl",
            "red",
            "</style><script>",
            "--><img src=x>",
            "</noscript>",
            "&quot;&gt;",
            "",
        ])
        .prop_map(str::to_owned),
        css(),
        "\\PC{0,8}",
    ];
    (name, value, 0_u8..4).prop_map(|(name, value, quotes)| match quotes {
        0 => format!(" {name}={value}"),
        1 => format!(" {name}='{value}'"),
        _ => format!(" {name}=\"{}\"", value.replace('"', "&quot;")),
    })
}

fn css() -> impl Strategy<Value = String> {
    let piece = prop::sample::select(vec![
        "color",
        "background",
        "margin",
        "width",
        "height",
        "overflow",
        "visible",
        "opacity",
        "display",
        "none",
        "block",
        "inherit",
        "transparent",
        "print",
        "position",
        "font-family",
        "content",
        ":",
        ";",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        ",",
        " ",
        "red",
        "fixed",
        "-1px",
        "1e3px",
        "0.333333em",
        "50%",
        "#fff",
        "#a",
        ".b",
        "*",
        ">",
        "+",
        "~",
        "!important",
        "url(",
        "url(https://example.com/a)",
        "url('cid:a')",
        "calc(",
        "rgb(1,2,3)",
        "linear-gradient(",
        "\"",
        "'",
        "\\",
        "\\3c ",
        "<",
        "</style",
        "/*",
        "*/",
        "@media",
        "@import",
        "screen",
        "body",
        "html",
        "a",
        "p",
        ":hover",
        ":not(",
        ":nth-child(",
        "2n+1",
        "-",
        "/",
        "&",
        "--x",
        "var(--x)",
        "\n",
        "é",
        "<!--",
        "-->",
    ]);
    prop::collection::vec(piece, 0..12).prop_map(|pieces| pieces.concat())
}

fn piece() -> impl Strategy<Value = String> {
    prop_oneof![
        6 => (tag(), prop::collection::vec(attribute(), 0..3), prop::bool::weighted(0.1)).prop_map(
            |(tag, attributes, closed)| {
                format!("<{tag}{}{}>", attributes.concat(), if closed { "/" } else { "" })
            }
        ),
        5 => tag().prop_map(|tag| format!("</{tag}>")),
        3 => prop::sample::select(vec![
            "x", " ", "\n", "&lt;b&gt;", "&nbsp;", "<!--", "-->", "--!>", "<!-->", "<![CDATA[", "]]>",
            "<", ">", "\"", "'", "\0", "\r", "\u{202e}", "&#13;", "</", "<!", "<?", "&",
        ]).prop_map(str::to_owned),
        1 => css().prop_map(|css| format!("<style>{css}</style>")),
        1 => (css(), css()).prop_map(|(a, b)| format!("<style>{a}{{{b}}}</style>")),
        1 => "\\PC{0,6}",
    ]
}

/// Elements that can be plain and some that never are, with their attributes.
fn drawing_tag() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec![
        "p",
        "div",
        "span",
        "blockquote",
        "a href=https://example.com/",
        "li",
        "td",
        "td width=1",
        "table",
        "table border=0",
        "table border=1",
        "table rules=all",
        "table width=100%",
        "tr bgcolor=red",
        "hr",
        "img src=cid:a",
        "mark",
        "font color=black",
        "font color=red",
        "font size=7",
        "h6",
        "small",
        "p hidden",
        "body bgcolor=white",
        "body text=#000000",
        "div align=right",
    ])
}

fn declaration() -> impl Strategy<Value = String> {
    let property = prop::sample::select(vec![
        "border",
        "border-left",
        "border-top",
        "border-right",
        "border-style",
        "border-width",
        "background",
        "background-color",
        "color",
        "outline",
        "box-shadow",
        "width",
        "height",
        "max-width",
        "min-height",
        "overflow",
        "float",
        "display",
        "position",
        "transform",
        "white-space",
        "word-break",
        "overflow-wrap",
        "letter-spacing",
        "word-spacing",
        "line-height",
        "font-size",
        "font",
        "margin",
        "margin-left",
        "padding",
        "text-indent",
        "text-decoration",
        "vertical-align",
        "list-style",
        "visibility",
        "opacity",
        "flex",
        "gap",
        "text-overflow",
        "unknown",
    ]);
    let value = prop::sample::select(vec![
        "0",
        "none",
        "1px",
        "600px",
        "-9px",
        "50%",
        "100%",
        "1.5",
        "normal",
        "nowrap",
        "auto",
        "inherit",
        "initial",
        "1px solid",
        "solid blue 1.5pt",
        "solid",
        "red",
        "black",
        "transparent",
        "hidden",
        "left",
        "block",
        "inline",
        "inline-block",
        "absolute",
        "underline",
        "overline",
        "12px a",
        "12px/0 a",
        "url(cid:a)",
        "calc(1px * 2)",
        "none none none solid",
    ]);
    (property, value, prop::bool::weighted(0.1)).prop_map(|(property, value, important)| {
        format!(
            "{property}:{value}{}",
            if important { " !important" } else { "" }
        )
    })
}

proptest! {
    // Markup has more ways to combine than 256 cases reach; `PROPTEST_CASES` asks for still more.
    #![proptest_config(ProptestConfig::with_cases(ProptestConfig::default().cases.max(1000)))]

    #[test]
    fn any_markup_becomes_safe_and_stable(pieces in prop::collection::vec(piece(), 0..30)) {
        check(&pieces.concat());
    }

    #[test]
    fn links_in_anything_are_reported(
        pieces in prop::collection::vec(
            prop_oneof![
                Just("<a href=https://example.com/1>".to_owned()),
                Just("<a href=mailto:a@example.com>".to_owned()),
                Just("<a name=x>".to_owned()),
                Just("</a>".to_owned()),
                Just("<table><tr><td>".to_owned()),
                Just("<object>".to_owned()),
                Just("</table>".to_owned()),
                Just("<b>".to_owned()),
                Just("x".to_owned()),
                piece(),
            ],
            0..30,
        ),
    ) {
        // The checker compares the links in the result with those reported, in order.
        check(&pieces.concat());
    }

    #[test]
    fn any_text_becomes_safe_and_stable(text in any::<String>()) {
        check(&text);
    }

    #[test]
    fn any_style_becomes_safe_and_stable(a in css(), b in css(), c in css()) {
        check(&format!("<style>{a}{{{b}}}{c}</style><p style=\"{}\">x", b.replace('"', "&quot;")));
    }

    /// What a plain message must not have is looked for by the checker.
    #[test]
    fn what_is_drawn_with_never_stays_in_a_plain_message(
        parts in prop::collection::vec((drawing_tag(), prop::collection::vec(declaration(), 0..3)), 1..5),
        rule in prop::option::weighted(0.3, (drawing_tag(), declaration())),
    ) {
        let mut html = String::new();
        if let Some((tag, declaration)) = rule {
            let name = tag.split(' ').next().unwrap_or(tag);
            html = format!("<style>{name}{{{declaration}}}</style>");
        }
        for (tag, style) in parts {
            write!(html, "<{tag} style=\"{}\">x", style.join(";")).unwrap();
        }
        check(&html);
    }

    #[test]
    fn text_without_markup_is_shown_as_it_is(text in "[a-zA-Z0-9<>&\"' \u{e9}]{1,40}") {
        let escaped = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let html = format!("<p>.{escaped}.</p>");
        let result = my_mail_sanitize::sanitize(&html, &my_mail_sanitize::Policy::default());
        prop_assert_eq!(result.body(), format!("<my-mail-body>{html}</my-mail-body>"));
    }
}
