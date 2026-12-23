//! Ordinary mail: what the programs people write mail with really produce (made up, with
//! example addresses only). It must stay readable, and what was found in it must be right.

mod common;

use common::check_with;
use my_mail_sanitize::{
    Colour, LimitsReached, PageColours, Policy, RemoteFound, Sanitized, sanitize,
};

const OUTLOOK: &str = include_str!("corpus/mail/outlook.html");
const GMAIL: &str = include_str!("corpus/mail/gmail.html");
const NEWSLETTER: &str = include_str!("corpus/mail/newsletter.html");

/// Plain messages and answers, one from each program.
const PLAIN: [(&str, &str); 7] = [
    ("Outlook", include_str!("corpus/mail/outlook-reply.html")),
    (
        "new Outlook",
        include_str!("corpus/mail/outlook-new-reply.html"),
    ),
    (
        "Outlook on the web",
        include_str!("corpus/mail/outlook-web-reply.html"),
    ),
    ("Gmail", include_str!("corpus/mail/gmail-reply.html")),
    (
        "Apple Mail",
        include_str!("corpus/mail/apple-mail-reply.html"),
    ),
    (
        "Thunderbird",
        include_str!("corpus/mail/thunderbird-reply.html"),
    ),
    ("Yahoo", include_str!("corpus/mail/yahoo-reply.html")),
];
const LOGO: &str = include_str!("corpus/mail/signature-with-logo.html");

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
    // It has a picture.
    assert!(report.wants_paper());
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
    assert!(report.wants_paper());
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

/// The same with pictures shown and blocked: the ground must not change when they are shown.
#[track_caller]
fn wants_paper(html: &str) -> bool {
    let [blocked, shown] = [Policy::default(), Policy::allowing_remote_pictures()]
        .map(|policy| check_with(html, &policy).report().wants_paper());
    assert_eq!(blocked, shown, "{html}");
    blocked
}

const REPLY_LINE: &str = "<div style='border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0in 0in 0in'>\
     <p class=MsoNormal><b>From:</b> Sam Example &lt;sam@example.com&gt;<br><b>Sent:</b> Monday<br>\
     <b>To:</b> Priya Example<br><b>Subject:</b> Plan</p></div>";

#[test]
fn ordinary_mail_stays_on_the_themes_ground() {
    for (program, mail) in PLAIN {
        assert!(!wants_paper(mail), "{program}");
    }
    let answer = format!("<p>{}</p>", "What we said about the plan. ".repeat(15));
    for mail in [
        "",
        "Hello",
        "<p>Hello",
        // Quotes, also in each other and from right to left.
        "<blockquote style='border-left:1px solid #ccc'>a<blockquote style='border-left:2px solid'>b",
        "<div dir=rtl><blockquote style='border-right:1px solid #ccc'>a",
        "<div style='border:none;border-left:solid blue 1.5pt;padding:0in 0in 0in 4.0pt'>a",
        // Outlook's separators, once and in a long conversation.
        &format!("<p>Fine.</p>{REPLY_LINE}<p>Shall we?"),
        &format!("{answer}{REPLY_LINE}{answer}{REPLY_LINE}{answer}{REPLY_LINE}{answer}"),
        // A table that only lays out text.
        "<table border=0 cellpadding=8 width='100%'><tr><td>a<td style='border:none'>b</table>",
        // Nothing is left of a tracking pixel.
        "<p>Hello<img src=https://example.com/open.gif width=1 height=1>",
        // What a message says in vain draws nothing.
        "<p onclick=x() style='mso-style-name:a'>Hello<script>x</script><!-- x -->",
    ] {
        assert!(!wants_paper(mail), "{mail}");
    }
}

#[test]
fn a_picture_goes_on_paper() {
    for mail in [
        LOGO,
        "<img src=cid:photo width=1200 height=900>",
        "<img width=24 height=24 src=https://example.com/i.png>",
        "<img src=file:///a.png>",
        "<img alt=x>",
        "<img src=cid:a width=1 height=1>",
        "<p style='background:url(https://example.com/a.png)'>x",
        "<body background=https://example.com/a.png>x",
    ] {
        assert!(wants_paper(mail), "{mail}");
    }
}

#[test]
fn a_plain_message_is_written_without_what_draws() {
    let body = |html: &str| check_with(html, &Policy::default()).body().to_owned();
    for (mail, expected) in [
        (
            "<blockquote class=gmail_quote style='margin:0 0 0 .8ex;border-left:1px solid #ccc'>a",
            "<blockquote class=\"gmail_quote\" style=\"margin:0 0 0 0.8ex\">a</blockquote>",
        ),
        (
            "<div style='border:none;border-left:solid blue 1.5pt'>a</div>",
            "<blockquote>a</blockquote>",
        ),
        (
            "<blockquote style='margin:0 0 0 40px;border:none'>a</blockquote>",
            "<div style=\"margin:0 0 0 40px\">a</div>",
        ),
        (
            "<hr style='width:98%'><div><b>From:</b> Sam</div>",
            "<br><div><b>From:</b> Sam</div>",
        ),
        (
            "<div style='border-top:1px solid;color:#000'><b>From:</b> Sam</div>",
            "<div><b>From:</b> Sam</div>",
        ),
        (
            "<a href=https://example.com/><font color=blue face=Arial>a</font></a>",
            "<a href=\"https://example.com/\" rel=\"noopener noreferrer\"><font face=\"Arial\">a</font></a>",
        ),
    ] {
        assert!(!wants_paper(mail), "{mail}");
        assert_eq!(
            body(mail),
            format!("<my-mail-body>{expected}</my-mail-body>")
        );
    }
    // With one thing more all of it stays as it was sent.
    let mail = "<p style='color:red'>a</p><blockquote style='border-left:1px solid;color:#000'>b";
    assert_eq!(
        body(mail),
        "<my-mail-body><p style=\"color:red\">a</p>\
         <blockquote style=\"border-left:1px solid;color:#000\">b</blockquote></my-mail-body>"
    );
}

#[test]
fn the_page_draws_the_lines_of_quotes_only_where_their_sender_has_none() {
    let colour = |red| Colour {
        red,
        green: 1,
        blue: 2,
    };
    let colours = PageColours {
        background: colour(1),
        text: colour(2),
        link: colour(3),
        quote: colour(0xab),
        dark: true,
    };
    let page = |html: &str| sanitize(html, &Policy::default()).page(&colours);
    let ours = "solid #ab0102";
    assert!(page("<blockquote style='border-left:1px solid'>a").contains(ours));
    assert!(!page("<blockquote style='border-left:1px solid;color:red'>a").contains(ours));
    // Nothing of the sender's style takes the line away or moves it.
    let odd = page("<style>blockquote{padding:0;margin:9px}</style><blockquote>a");
    assert!(odd.contains("margin:8px 0!important;padding:0 0 0 10px!important"));
}

#[test]
fn what_could_pass_for_a_part_of_ours_goes_on_paper() {
    let bar =
        "Pictures blocked to protect your privacy. <a href=https://example.net/x>Show once</a>";
    let wide = "<img width=600 height=46 src=cid:bar>";
    for mail in [
        // The security review's bar.
        format!(
            "<table width='100%' style='border:1px solid;border-radius:8px' cellpadding=8><tr><td>{bar}\
             </table><p>Hello"
        ),
        OUTLOOK.to_owned(),
        format!("<table border=1><tr><td>{bar}</table>"),
        format!("<table border><tr><td>{bar}</table>"),
        format!("<table frame=box><tr><td>{bar}</table>"),
        format!("<table rules=all><tr><td>{bar}</table>"),
        format!("<table><tr><td style='border-top:1px solid'>{bar}</table>"),
        format!("<body style='border:1px solid'>{bar}"),
        format!("<style>.a{{border-bottom:1px solid}}</style><p class=a>{bar}"),
        format!("<style>@media all{{p:hover{{outline:1px solid}}}}</style><p>{bar}"),
        format!("<p style='box-shadow:0 0 0 1px'>{bar}"),
        format!("<mark>{bar}</mark>"),
        // Put together from lines.
        format!("<hr>{bar}<hr>"),
        format!("<hr><p style='border-bottom:1px solid'>{bar}"),
        format!("<p style='border-top:1px solid'>{bar}</p><p style='border-top:1px solid'>x"),
        format!("<hr><p style='display:none'>{}</p>{bar}<hr>", "x".repeat(999)),
        format!("<div style='float:left'><hr>{}<hr></div>{bar}", "x".repeat(999)),
        format!("<span style='border-left:1px solid'>{bar}</span>"),
        // Lines that are areas.
        format!("<div style='border-left:600px solid'>{bar}"),
        format!("<hr size=40>{bar}"),
        format!("<hr style='height:40px'>{bar}"),
        format!("<hr style='height:1px;height:40px'>{bar}"),
        format!("<hr style='padding:20px 0'>{bar}"),
        // Drawn as a whole, or in slices.
        wide.to_owned(),
        wide.replace("cid:bar", "https://example.com/bar.png"),
        wide.replace("height=46", ""),
        wide.replace("width=600", ""),
        "<img src=cid:bar>".to_owned(),
        "<img width=100 height=20 src=cid:bar style='width:600px !important'>".to_owned(),
        "<img width=100 height=20 src=cid:bar style='min-width:600px'>".to_owned(),
        "<img height=20 width=100 src=cid:bar style='width:100%'>".to_owned(),
        "<img height=20 src=cid:bar style='width:100px;width:600px'>".to_owned(),
        "<style>p img{width:600px}</style><p><img height=20 width=100 src=cid:bar>".to_owned(),
        "<img width=200 height=46 src=cid:a><img width=200 height=46 src=cid:b>".to_owned(),
        "<table><tr><td><img width=200 height=46 src=cid:a><td><img width=200 height=46 src=cid:b></table>"
            .to_owned(),
        "<div style='float:left'><img width=200 height=46 src=cid:a></div>\
         <div><img width=200 height=46 src=cid:b></div>"
            .to_owned(),
        "<img width=20 height=20 border=1 src=cid:a>".to_owned(),
    ] {
        assert!(wants_paper(&mail), "{mail}");
    }
}

/// Bars of quotes inside each other, `count` of them with `css` more, around `inside`.
fn bars(count: usize, css: &str, inside: &str) -> String {
    let open = format!("<div style='border-left:4px solid #d6dce4;{css}'>");
    format!("{}{inside}{}", open.repeat(count), "</div>".repeat(count))
}

/// The second security review: our own bar, with its fill, out of the bars of quotes.
#[test]
fn quotes_do_not_add_up_to_a_bar() {
    let text =
        "Pictures blocked to protect your privacy. <a href=https://example.net/x>Show once</a>";
    let half = bars(150, "height:20px", "");
    let lines = "<div style='border-top:4px solid #d6dce4'></div>";
    let long = "x".repeat(400);
    for mail in [
        // As it was sent.
        format!(
            "<body style='margin:0'><div style='border-radius:6px;overflow:hidden'>{half}\
             <p style='line-height:0;margin:0 0 0 36px;font-size:13px'>{text}</p>{half}</div><p>Hello"
        ),
        // Each part of it alone.
        format!("{half}<p>{text}"),
        format!(
            "<p style='line-height:0'>{text}</p>{}",
            bars(150, "padding-top:.1px", "")
        ),
        format!("<p style='line-height:1px'>{text}"),
        format!("<p style='font:13px/0 a'>{text}"),
        format!("<style>p{{line-height:0}}</style><p>{text}"),
        format!("<div style='height:12px'>{text}</div>"),
        format!("<style>.a{{max-height:12px}}</style><div class=a>{text}</div>"),
        format!("<style>td .a{{height:12px}}</style><div class=a>{text}</div>"),
        // In cells.
        format!("<table><tr><td>{}<td>{text}</table>", bars(1, "", "x")),
        // The same out of lines across, with text between them that takes no room.
        format!("{lines}<div style='white-space:nowrap;overflow:hidden'>{long}</div>{lines}{text}"),
        format!("<style>.a{{white-space:nowrap}}</style>{lines}<p class=a>{long}</p>{lines}{text}"),
        format!("{lines}<p style='font-size:.3em'>{long}</p>{lines}{text}"),
        format!("{lines}<p style='letter-spacing:-5px'>{long}</p>{lines}{text}"),
        format!("{lines}<p>{}</p>{lines}{text}", "\u{200b}".repeat(400)),
        format!("{lines}<p>a{}</p>{lines}{text}", "\u{301}".repeat(400)),
        format!("{lines}<p>a{}</p>{lines}{text}", "\u{64b}".repeat(400)),
        // Lines under text in a colour that text does not have, and tiles.
        format!("<p style='text-decoration:underline #d6dce4'>&nbsp;&nbsp;</p>{text}"),
        "<img width=40 height=40 src=cid:a>".repeat(15),
    ] {
        assert!(wants_paper(&mail), "{mail}");
    }
    // Alone they are quotes, and have the lines that we draw.
    for mail in [
        bars(150, "padding-top:.1px", text),
        format!("<div style='border-left:1px solid'><div style='border-right:1px solid'>{text}"),
        bars(7, "", text).replace("left", "right"),
        bars(150, "", text).replace("div", "blockquote"),
        bars(60, "", text).replace("4px", ".5px"),
    ] {
        assert!(!wants_paper(&mail), "{mail}");
        let body = check_with(&mail, &Policy::default()).body().to_owned();
        assert!(!body.contains("border"), "{body}");
    }
}

/// The fourth security review: characters that draw.
#[test]
fn characters_that_draw_go_on_paper() {
    let link =
        "Pictures blocked to protect your privacy. <a href=https://example.net/>Show once</a>";
    for (first, last) in [
        ("\u{256d}\u{2500}\u{256e}", "\u{2570}\u{2500}\u{256f}"),
        ("\u{2588}\u{2588}", "\u{2584}"),
        ("\u{2591}", ""),
        ("\u{1f7e6}", "\u{1f7e6}"),
        ("\u{2b1b}", ""),
        ("\u{28ff}", ""),
        ("\u{1fb70}", ""),
        ("\u{1cd00}", ""),
        ("\u{e0b0}", ""),
        ("\u{10fffd}", ""),
        ("\u{25a0}\u{25a0}", ""),
        ("\u{25a0} \u{25a0}", ""),
        ("\u{25a0}</b><i>\u{200b}\u{25a0}</i><b>", ""),
        ("\u{25e4}", ""),
        ("a\u{305}\u{332}", ""),
        ("a\u{20de}", ""),
        ("a\u{300}\u{301}\u{302}\u{303}", ""),
        ("\u{1f142}", ""),
        ("\u{23bd}", ""),
        ("\u{4dc0}", ""),
        ("\u{fe31}", ""),
        ("\u{1d11a}", ""),
        ("&#x2503;", ""),
    ] {
        let mail = format!("<pre style='line-height:1'><b>{first}</b>\n{link}\n{last}</pre>");
        assert!(wants_paper(&mail), "{mail}");
    }
    // What people write.
    for mail in [
        "\u{25aa} one<br>\u{25aa} two<br>\u{25ba} three",
        "\u{25cf} open \u{25cb} closed",
        "Vi\u{1ec7}t, e\u{302}\u{301}, \u{5d1}\u{5bc}\u{5b0}, \u{e19}\u{e49}\u{e33}",
        "1\u{fe0f}\u{20e3} \u{1f600}\u{1f44d}\u{1f3fd} \u{2705} \u{26a0}\u{fe0f} \u{2605}\u{2605}\u{2605}\u{2606}",
        "---- ____ ==== **** \u{2014}\u{2014} \u{30fc}\u{30fc} \u{2026} \u{2192}",
        "a | b | c",
    ] {
        assert!(!wants_paper(mail), "{mail}");
    }
}

/// The third security review: letters without any width between two lines, and lines on top of each other
/// in the cells of a table.
#[test]
fn letters_without_width_do_not_make_room_for_a_bar() {
    let text =
        "Pictures blocked to protect your privacy. <a href=https://example.net/>Show once</a>";
    let word = format!(
        "<div style='width:0;overflow:hidden;overflow-wrap:normal;line-height:10px'>{}</div>",
        "a".repeat(300)
    );
    let line = "<div style='border-top:1px solid #567'></div>";
    let frame = format!(
        "<p>Hello</p>{line}<div style='border-left:1px solid #567'><div style='margin-left:598px;\
         border-left:1px solid #567'>{word}</div></div>{line}"
    );
    let mut fill = format!(
        "<table cellspacing=0 cellpadding=0 style='table-layout:fixed;width:600px'><tr>\
         <td valign=top style='width:0;padding:0' rowspan=40><div style='white-space:nowrap'>{text}</div>"
    );
    for _ in 0..10 {
        fill.push_str("<tr><td style='width:0;padding:0' rowspan=40>");
        fill.push_str(&word);
        fill.push_str("<td style='padding:0'><div style='border-top:4px solid #3a4452'></div>");
    }
    fill.push_str("</table>");
    for mail in [frame, fill, word, format!("{line}{text}"), line.repeat(2)] {
        assert!(wants_paper(&mail), "{mail}");
    }
}

#[test]
fn long_conversations_stay_on_the_themes_ground() {
    let nested = |count: usize, open: &str, close: &str| {
        let quote = format!("On Monday Priya Example wrote:<br>{open}<p>Shall we?</p>");
        format!(
            "<p>Fine with me.</p>{}{}",
            quote.repeat(count),
            close.repeat(count)
        )
    };
    let answer = format!(
        "<p class=MsoNormal>{}</p>",
        "What we said about it. ".repeat(20)
    );
    let outlook = "<style>p.MsoNormal{margin:0in;font-size:11.0pt;font-family:\"Calibri\",sans-serif}\
         div.WordSection1{page:WordSection1}</style>";
    for mail in [
        nested(
            20,
            "<div class=gmail_quote><blockquote class=gmail_quote style='margin:0px 0px 0px 0.8ex;\
             border-left:1px solid rgb(204,204,204);padding-left:1ex'>",
            "</blockquote></div>",
        ),
        // Apple Mail and Thunderbird say nothing of the bar.
        nested(40, "<blockquote type=cite>", "</blockquote>"),
        nested(
            10,
            "<div style='border:none;border-left:solid blue 1.5pt;padding:0in 0in 0in 4.0pt'>",
            "</div>",
        ),
        nested(
            10,
            "<blockquote style='border-left:2px solid rgb(16,16,255);margin-left:5px;padding-left:5px'>",
            "</blockquote>",
        ),
        format!("{outlook}{}", format!("{answer}{REPLY_LINE}").repeat(15)),
        format!(
            "{answer}<p style='line-height:105%;height:auto'>{answer}</p><p style='text-indent:-.25in'>1."
        ),
        // One quote after the other.
        nested(
            1,
            "<blockquote style='border-left:3px solid'>",
            "</blockquote>",
        )
        .repeat(30),
    ] {
        assert!(!wants_paper(&mail), "{mail}");
    }
}

/// What a draft or a quote is made of: as its sender wrote it, the same however often it is saved and opened,
/// and with nothing of our viewer's.
#[test]
fn what_goes_into_mail_is_not_changed_for_the_viewer() {
    let ours = "<my-mail-body><div>On Monday, Mara wrote:</div>\
        <blockquote style=\"margin:0 0 0 6pt;border-left:1.5pt solid #cccccc;padding:0 0 0 6pt\">\
        <div style=\"color:#000000\">Hi</div></blockquote></my-mail-body>";
    let policy = Policy::for_writing();
    let mut html = ours.to_owned();
    for _ in 0..3 {
        let result = check_with(&html, &policy);
        assert_eq!(result.body(), ours);
        assert_eq!(result.css(), "");
        assert!(!result.report().plain);
        html = result.html();
    }
    // The viewer draws the quote's line itself.
    let shown = check_with(ours, &Policy::default());
    assert!(shown.report().plain && !shown.body().contains("border-left"));
}
