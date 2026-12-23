//! HTML sanitising for message bodies (ARCHITECTURE §7).
//!
//! Every message is written by a stranger. [`sanitize`] turns its HTML into HTML that is safe to
//! show in the viewer (Qt `WebEngine` with JavaScript off) and says what it found on the way:
//! remote content it blocked, the inline parts the message shows, and where its links go.
//!
//! How it works, in the order of the modules: `parse` builds the tree a browser would build,
//! under limits; `write` writes the parts of it that are on the allow-lists
//! (`names` for HTML, `css` for style, `urls` for addresses), every value read and written
//! anew; `second` has ammonia check the result. Then the result is parsed and written again
//! until nothing changes, so the viewer's parser sees the same tree that was checked: markup that
//! changes its meaning when it is parsed twice (mutation XSS) does not survive.
//!
//! The work is proportional to the size of the message and bounded by [`Limits`] and a budget of
//! steps beyond which only the text is shown (`flat`), but a large message takes tens of
//! milliseconds and one made to be slow a second or two: call [`sanitize`] on a blocking thread
//! (`tokio::task::spawn_blocking`), never on the interface's.

mod aloud;
mod css;
mod dom;
mod flat;
mod found;
mod guard;
mod links;
mod names;
mod page;
mod parse;
mod picture;
mod plain;
mod policy;
mod report;
mod second;
mod text;
mod urls;
mod write;

use std::fmt;

pub use aloud::ReadAloud;
pub use links::{ChosenLink, Link};
pub use names::{BODY_ELEMENT, LINE_ELEMENTS};
pub use page::{Colour, PageColours};
pub use picture::{
    Format, MAX_MESSAGE_PIXELS, MAX_PIXELS, MAX_SIDE, Picture, PictureProblem, PictureRoom,
};
pub use policy::{Limits, Policy, Purpose, RemoteContent};
pub use report::{LimitsReached, RemoteFound, Report};
pub use urls::{CID_SCHEME, content_id_of, remote_picture_url};

use write::Written;

/// How often a result is read again before only its text is kept. Real mail needs one or two
/// rounds.
const MAX_ROUNDS: usize = 8;

/// The rounds in which every value may still change. In those after them a value that does is left
/// out, so it costs itself and not the message's markup.
const FREE_ROUNDS: usize = 4;

/// A sanitised message.
#[derive(Clone, PartialEq, Eq)]
pub struct Sanitized {
    body: String,
    css: String,
    /// The quotes have no line of their sender's: the page draws ours.
    draws_quotes: bool,
    policy: Policy,
    report: Report,
}

impl Sanitized {
    /// The message: one [`BODY_ELEMENT`] and what is in it.
    #[must_use]
    pub fn body(&self) -> &str {
        &self.body
    }

    /// The rules of the message's style sheets. They would match anything in a page:
    /// [`page`](Self::page) confines them to the message.
    #[must_use]
    pub fn css(&self) -> &str {
        &self.css
    }

    /// The message as one piece of HTML, style sheet first: what [`sanitize`] turns into the same
    /// message again. For showing, use [`page`](Self::page).
    #[must_use]
    pub fn html(&self) -> String {
        html(&self.css, &self.body)
    }

    /// What the message shows as text for a screen reader, in its order: a line for each block, marks
    /// for the items of lists, `, ` between the cells of a row, and what pictures say they show. What
    /// is not seen is left out (hidden, cut off, too small, in the colour of what is behind it), as far as
    /// that can be told without a page, and what is seen is there even if the sender keeps it from screen
    /// readers (`aria-hidden`): both get the same message. It ends at `most` bytes.
    ///
    /// The message is read once more for it. Most take a few milliseconds, one made to be slow up to a
    /// second: call it on another thread than the interface's, and only where the text is wanted. Of a
    /// message made to take longer it is all the text there is, what is not seen too.
    #[must_use]
    pub fn read_aloud(&self, most: usize) -> ReadAloud {
        // A thread of 1500 replies takes half of it.
        self.read_aloud_within(most, parse::MAX_WORK / 10)
    }

    /// The same with at most this much work, in the steps of [`parse::MAX_WORK`].
    fn read_aloud_within(&self, most: usize, mut work: u64) -> ReadAloud {
        let html = self.html();
        let limits = &self.policy.limits;
        parse::parse(&html, limits, &mut LimitsReached::default(), &mut work).map_or_else(
            || {
                let more = Limits {
                    max_output_bytes: most.saturating_add(4),
                    ..*limits
                };
                let mut text = flat::plain(&self.body, &more);
                let is_whole = text.len() <= most;
                text.truncate(text.floor_char_boundary(most));
                ReadAloud { text, is_whole }
            },
            |nodes| write::aloud(&nodes, html.len(), &self.policy, most),
        )
    }

    /// What was found in the message.
    #[must_use]
    pub const fn report(&self) -> &Report {
        &self.report
    }
}

impl fmt::Debug for Sanitized {
    /// Sizes only: the message must not reach a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sanitized")
            .field("body_bytes", &self.body.len())
            .field("css_bytes", &self.css.len())
            .field("draws_quotes", &self.draws_quotes)
            .field("remote_content", &self.policy.remote_content)
            .field("report", &self.report)
            .finish()
    }
}

fn html(css: &str, body: &str) -> String {
    if css.is_empty() {
        body.to_owned()
    } else {
        format!("<style>{css}</style>{body}")
    }
}

/// Whether `text` has characters that draw lines or fill areas and so could make a box that looks like one of
/// ours (ARCHITECTURE §7.2). What does goes on paper.
#[must_use]
pub fn draws(text: &str) -> bool {
    text::Drawing::default().draws(text)
}

/// Sanitises the HTML body of a message.
///
/// It never fails: whatever the input is, the result is safe to show, and what had to be left out
/// is in the [`Report`]. Sanitising a result again ([`Sanitized::html`]) with the same policy
/// changes nothing.
///
/// Should the markup still change after several rounds of writing and parsing, or take too much
/// work, only its text and line breaks are kept, and [`LimitsReached::markup`] says so.
#[must_use]
pub fn sanitize(html: &str, policy: &Policy) -> Sanitized {
    let end = html.floor_char_boundary(policy.limits.max_input_bytes);
    let mut limits = LimitsReached {
        input: end < html.len(),
        ..LimitsReached::default()
    };
    let (written, remote, plain) = markup(&html[..end], policy, &mut limits).unwrap_or_else(|| {
        // What the attempt ran into is not true of the text.
        limits = LimitsReached {
            input: limits.input,
            markup: true,
            ..LimitsReached::default()
        };
        let nodes = flat::text_only(&html[..end], &policy.limits, &mut limits);
        let text = write::write(&nodes, end, policy, false, &mut limits);
        let plain = text.plain;
        (text, RemoteFound::default(), plain)
    });
    let sanitized = Sanitized {
        body: written.body,
        css: written.css,
        draws_quotes: written.plain,
        policy: *policy,
        report: Report {
            remote,
            inline_parts: written.found.inline_parts,
            data_pixels: written.found.data_pixels,
            data_left_out: written.found.data_left_out,
            links: written.links.into_iter().map(Link::from).collect(),
            plain,
            limits,
        },
    };
    tracing::debug!(input_bytes = html.len(), result = ?sanitized, "sanitised a message");
    sanitized
}

/// The text of a message's HTML without its markup, for the search index and wherever the message is
/// wanted as text: a line for each block, runs of white space as one space. Style sheets, scripts,
/// the title, form fields and pictures (their descriptions too) are left out.
///
/// It never fails, and reads the message once, so its cost follows the size; what is beyond
/// [`Limits::max_input_bytes`] is not read and the text ends at [`Limits::max_output_bytes`]. The
/// result is text, not HTML: a `<` in it is a `<` the message shows. Like [`sanitize`], call it on a
/// blocking thread.
#[must_use]
pub fn plain_text(html: &str, limits: &Limits) -> String {
    flat::plain(html, limits)
}

/// The message with its markup, the remote content it wanted and whether it is plain; `None`
/// when that takes too much work or does not settle.
fn markup(
    html: &str,
    policy: &Policy,
    limits: &mut LimitsReached,
) -> Option<(Written, RemoteFound, bool)> {
    let mut work = policy.limits.max_work;
    let first = round(html, policy, false, limits, &mut work)?;
    // What the message wanted is only visible now; in later rounds it is gone.
    let remote = first.found.remote;
    let plain = first.plain;
    let data_left_out = first.found.data_left_out;
    let mut last = settle(first, policy, limits, &mut work)?;
    last.found.data_left_out |= data_left_out;
    Some((last, remote, plain))
}

/// Repeats the rounds until our own writer and ammonia both leave the result as it is.
fn settle(
    first: Written,
    policy: &Policy,
    limits: &mut LimitsReached,
    work: &mut u64,
) -> Option<Written> {
    let mut current = first;
    for number in 0..MAX_ROUNDS {
        let last_rounds = number >= FREE_ROUNDS;
        let source = html(&current.css, &current.body);
        let next = round(&source, policy, last_rounds, limits, work)?;
        if next.body != current.body || next.css != current.css {
            current = next;
            continue;
        }
        let cleaned = second::clean(&next.body);
        if cleaned == next.body {
            return Some(next);
        }
        tracing::warn!("ammonia changed a sanitised message");
        let source = html(&next.css, &cleaned);
        current = round(&source, policy, last_rounds, limits, work)?;
    }
    None
}

/// Parses and writes once.
fn round(
    html: &str,
    policy: &Policy,
    last_rounds: bool,
    limits: &mut LimitsReached,
    work: &mut u64,
) -> Option<Written> {
    let nodes = parse::parse(html, &policy.limits, limits, work)?;
    Some(write::write(
        &nodes,
        html.len(),
        policy,
        last_rounds,
        limits,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::MAX_WORK;

    #[test]
    fn the_work_is_limited_by_the_policy() {
        let html = "<p>a <b>b</b></p>".repeat(100);
        let mut policy = Policy::default();
        assert!(!sanitize(&html, &policy).report().limits.markup);
        policy.limits.max_work = 10;
        let safe = sanitize(&html, &policy);
        assert!(safe.report().limits.markup && !safe.body().contains("<b>"));
        policy.limits.max_work = u64::MAX;
        assert!(!sanitize(&html, &policy).report().limits.markup);
    }

    /// The body of `html` with only its text, as when markup does not settle.
    fn text_only(html: &str, policy: &Policy) -> Written {
        let mut limits = LimitsReached::default();
        let nodes = flat::text_only(html, &policy.limits, &mut limits);
        write::write(&nodes, html.len(), policy, false, &mut limits)
    }

    #[test]
    fn text_alone_keeps_its_lines_and_is_stable() {
        for (html, left) in [
            ("<p class=x>a<b>b</b></p><p>c</p>d", "ab<br>c<br>d"),
            ("<div><div><p>a</p></div></div>b<br><br>c", "a<br>b<br>c"),
            (
                "<a href=https://example.com>x</a><img src=cid:a alt=y>&lt;",
                "x&lt;",
            ),
            ("<table><tr><td>a<td>b<tr><td>c</table>", "a b<br>c"),
            ("<svg><p>a</p><svg/></svg>b<svg/>c", "bc"),
            ("<select><option>a<select>b</select></select>c", "c"),
            ("<textarea><p></textarea><title>a</title>b<plaintext>c", "b"),
            ("a<!-- b -->c <p> <p>\n d", "ac  \n<br> d"),
            ("<style>p{color:red}</style><script>x</script>a", "a"),
            ("", ""),
        ] {
            let written = text_only(html, &Policy::default());
            let expected = format!("<my-mail-body>{left}</my-mail-body>");
            assert_eq!(written.body, expected, "{html}");
            assert_eq!(written.css, "");
            assert!(written.links.is_empty() && written.found.inline_parts.is_empty());
            assert_eq!(sanitize(&written.body, &Policy::default()).body(), expected);
        }
    }

    #[test]
    fn a_screen_reader_gets_what_is_seen() {
        for (html, text) in [
            ("", ""),
            (" <p> a\n <b>b</b>c </p><p>d</p> ", "a bc\nd"),
            ("a<br><br>b", "a\nb"),
            ("x &lt;b&gt; &amp; y\u{202e}\u{0}", "x <b> & y"),
            ("a\u{a0}b", "a\u{a0}b"),
            // Cells, also those that are laid out with one another.
            ("<table><tr><td>a<td> <td>b<tr><td>c</table>", "a, b\nc"),
            ("<table><tr><td><p>a</p><td><p>b</p></table>", "a\nb"),
            // Lists.
            (
                "a<ul><li>b<ul><li>c</ul><li><p>d</p></ul>e",
                "a\n\u{2022} b\n\u{2022} c\n\u{2022} d\ne",
            ),
            (
                "<ol start=3><li>a<ul><li>x</ul><li>b<li value=9>c<li>d</ol>",
                "3. a\n\u{2022} x\n4. b\n9. c\n10. d",
            ),
            ("<ul><li></li></ul><p>a</p>", "\u{2022} a"),
            (
                "<ol start=9223372036854775807><li>a<li>b</ol>",
                "9223372036854775807. a\n9223372036854775807. b",
            ),
            ("<li>a", "\u{2022} a"),
            ("<pre>\na  b\n\nc</pre>d", "a b\nc\nd"),
            // Pictures by what they say of themselves.
            (
                "a<img src=cid:a alt='A dog'>b<img src=cid:b alt=' '><img src=cid:c>",
                "a A dog b",
            ),
            (
                "a<img src=https://example.com/a alt=spy width=1 height=1>b",
                "ab",
            ),
            // What is not seen, or not said.
            (
                "a<p style='display:none'>b<i>c</i></p><p hidden>d</p><p>e",
                "a\ne",
            ),
            (
                "<style>.h{display:none}</style>a<ul class=h><li>b</ul><span style='font-size:0'>c</span>d",
                "ad",
            ),
            (
                "a<i style='visibility:hidden'>b<b style='visibility:visible'>c</b></i>",
                "ac",
            ),
            (
                "a<b aria-hidden=true>b<img src=cid:a alt=c></b><b aria-hidden=false>d</b>",
                "ab c d",
            ),
            (
                "<p style='display:inline'>a</p><b style='display:block'>b</b>c",
                "a\nb\nc",
            ),
            (
                "<title>t</title><script>s</script><select><option>o</select>a",
                "a",
            ),
        ] {
            let safe = sanitize(html, &Policy::default());
            assert_eq!(
                safe.read_aloud(1000).text,
                text,
                "{html} as {}",
                safe.html()
            );
        }
    }

    #[test]
    fn what_is_not_seen_is_not_read_aloud() {
        // `x` is what nobody sees.
        for html in [
            "<p style='color:#fff'>x</p>",
            "<div style='background:#f6f6f6'><p style='color:#f5f5f5'>x</p></div>",
            "<table bgcolor=000000><tr><td><font color=black>x</font></table>",
            "<body bgcolor=#123456><p style='color:rgb(18, 52, 86)'>x",
            "<body style='color:white'>x",
            "<style>.p{color:white}</style><p class=p>x<b>x</b></p>",
            "<style>.p{color:white!important}</style><p class=p style='color:red'>x",
            "<div style='max-height:0;overflow:hidden'>x<p>x</p></div>",
            "<div style='height:1px;width:1px;overflow:hidden'>x</div>",
            "<span style='display:inline-block;width:0;overflow:hidden'>x</span>",
            "<div style='opacity:0'>x</div>",
            "<p style='font-size:1px'>x</p>",
            "<style>.a .b{display:none}</style><div class=a><p><i class=b>x</i></p></div>",
            "<style>div > p{display:none}</style><div><p>x</p></div>",
            "<style>#h.b{visibility:hidden}</style><p id=h class='c b'>x</p>",
            "<style>p.b{display:none}p{display:block}</style><p class=b>x</p>",
            "<style>p{display:none!important}</style><p style='display:block'>x</p>",
            "<style>@media screen{p{display:none}}</style><p>x</p>",
            "<p>o</p><style>p{display:none}</style>",
            "<style>body.k p{display:none}</style><body class=k><p>x</p>",
        ] {
            let safe = sanitize(html, &Policy::default());
            assert_eq!(safe.read_aloud(1000).text, "", "{html} as {}", safe.html());
        }
        // `o` is seen, or it cannot be told.
        for html in [
            "<p style='color:#ccc'>o</p>",
            "<div style='background:#000'><p style='color:#fff'>o</p></div>",
            "<div style='color:#fff'><p style='color:#000'>o</p></div>",
            "<div style='color:#fff'><a href=https://example.com/>o</a></div>",
            "<div style='background:linear-gradient(red,blue)'><p style='color:white'>o</p></div>",
            "<div style='background:url(cid:a) white;color:white'>o</div>",
            "<p style='color:rgba(255,255,255,.5)'>o</p>",
            "<table height=1><tr><td height=1 style='overflow:hidden'>o</table>",
            "<span style='width:0;height:0;overflow:hidden'>o</span>",
            "<div style='max-height:900px;overflow:hidden'>o</div>",
            "<p aria-hidden=true>o</p>",
            "<style>.a > .b{display:none}</style><div class=a><p><i class=b>o</i></p></div>",
            "<style>p{display:none}p.b{display:block}</style><p class=b>o</p>",
            "<style>p{display:none}</style><p style='display:block'>o</p>",
            "<style>p:first-child{display:none}[class]{display:none}</style><p class=a>o</p>",
            "<style>@media (max-width:9px){p{display:none}}</style><p>o</p>",
            "<style>i + p{display:none}</style><i></i><p>o</p>",
        ] {
            let safe = sanitize(html, &Policy::default());
            assert_eq!(safe.read_aloud(1000).text, "o", "{html} as {}", safe.html());
        }
    }

    #[test]
    fn the_text_for_a_screen_reader_ends_where_there_is_no_room() {
        let safe = sanitize("<p>one</p><ul><li>two \u{e9}</ul>", &Policy::default());
        for (most, text, is_whole) in [
            (100, "one\n\u{2022} two \u{e9}", true),
            (14, "one\n\u{2022} two \u{e9}", true),
            (13, "one\n\u{2022} two ", false),
            (6, "one", false),
            (0, "", false),
        ] {
            let aloud = safe.read_aloud(most);
            assert_eq!((&*aloud.text, aloud.is_whole), (text, is_whole), "{most}");
        }
        let nothing = sanitize("", &Policy::default()).read_aloud(0);
        assert!(nothing.is_whole);
        assert_eq!(
            format!("{:?}", safe.read_aloud(14)),
            "ReadAloud { text_bytes: 14, is_whole: true }"
        );
    }

    /// Many rules and deep nesting: the comparisons end.
    #[test]
    fn rules_made_to_be_slow_to_apply_are_given_up() {
        let rules = ".a .a .a .a .b{display:none}".repeat(2000);
        let html = format!(
            "<style>{rules}</style>{}{}",
            "<div class=a>".repeat(200),
            "<b class=b>o</b> ".repeat(2000)
        );
        let safe = sanitize(&html, &Policy::default());
        let started = std::time::Instant::now();
        let text = safe.read_aloud(200_000).text;
        assert!(text.contains('o'), "given up, so read");
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn a_message_that_takes_too_long_to_read_aloud_is_read_as_text() {
        let html = format!("<p hidden>x</p>{}", "<p>a <b>b</b></p>".repeat(3));
        let safe = sanitize(&html, &Policy::default());
        assert_eq!(safe.read_aloud(1000).text, "a b\na b\na b");
        // What is hidden is only known from the markup.
        let whole = safe.read_aloud_within(13, 1);
        assert_eq!((&*whole.text, whole.is_whole), ("x\na b\na b\na b", true));
        let start = safe.read_aloud_within(12, 1);
        assert_eq!((&*start.text, start.is_whole), ("x\na b\na b\na ", false));
    }

    #[test]
    fn plain_text_is_what_people_read() {
        for (html, text) in [
            ("", ""),
            (" <p> a\n <b>b</b>c </p><p>d</p> ", "a bc\nd"),
            ("a<br><br>b", "a\nb"),
            ("<table><tr><td>a<td>b<tr><td>c</table>", "a b\nc"),
            ("x &lt;b&gt; &amp; y", "x <b> & y"),
            (
                "<title>t</title><style>p{}</style><script>s</script>a<!-- c -->",
                "a",
            ),
            ("<img alt=y src=cid:a>\u{202e}a\u{0}b", "ab"),
            (
                "<p>unclosed <a href=https://example.com>link",
                "unclosed link",
            ),
        ] {
            assert_eq!(plain_text(html, &Limits::default()), text, "{html}");
        }
    }

    #[test]
    fn plain_text_keeps_to_the_limits() {
        let mut limits = Limits {
            max_output_bytes: 4,
            ..Limits::default()
        };
        assert_eq!(plain_text("aéééé", &limits), "aé");
        assert_eq!(plain_text("<p>ab</p><p>cde</p>", &limits), "ab\nc");
        assert_eq!(plain_text("<p>abcd</p><p>e</p>", &limits), "abcd");
        limits = Limits {
            max_input_bytes: 5,
            ..Limits::default()
        };
        assert_eq!(plain_text("abcdéf", &limits), "abcd");
    }

    #[test]
    fn text_alone_has_the_same_limits() {
        let mut policy = Policy::default();
        policy.limits.max_elements = 2;
        let body = text_only(&"<p>x</p>".repeat(5), &policy).body;
        assert_eq!(body, "<my-mail-body>x<br>x<br>x</my-mail-body>");
        let mut policy = Policy::default();
        policy.limits.max_output_bytes = "<my-mail-body>x<br>x".len();
        let body = text_only(&"<p>x</p>".repeat(5), &policy).body;
        assert_eq!(body, "<my-mail-body>x<br>x</my-mail-body>");
    }

    #[test]
    fn a_message_that_takes_too_much_work_is_shown_as_text() {
        // For each paragraph the parser looks through everything that is open.
        let mut html = "<span>".repeat(500);
        html.push_str(&"<p>x<img src=https://example.com/a.png></p>".repeat(60_000));
        let result = sanitize(&html, &Policy::default());
        let limits = result.report().limits;
        assert!(limits.markup && !limits.text_is_missing(), "{limits:?}");
        assert!(result.body().starts_with("<my-mail-body>x<br>x<br>x"));
        assert_eq!(result.body().matches('x').count(), 60_000);
        assert_eq!(result.report().remote, RemoteFound::default());
    }

    #[test]
    fn the_last_rounds_lose_what_still_changes_and_nothing_else() {
        let html = "<style>p { color: red }</style><p class=a style='color: RED' id=b>\
                    <a href='https://example.com/a'>x</a><a href=HTTPS://EXAMPLE.com>y</a>\
                    <img src='my-mail-cid:a' alt=z><img src=cid:b><b hidden=until-found>w";
        let mut work = MAX_WORK;
        let mut limits = LimitsReached::default();
        let written = round(html, &Policy::default(), true, &mut limits, &mut work).unwrap();
        assert_eq!(written.css, "");
        assert_eq!(
            written.body,
            "<my-mail-body><p class=\"a\" id=\"b\">\
             <a href=\"https://example.com/a\" rel=\"noopener noreferrer\">x</a>\
             <a rel=\"noopener noreferrer\">y</a>\
             <img src=\"my-mail-cid:a\" alt=\"z\"><img><b>w</b></p></my-mail-body>"
        );
        assert!(work < MAX_WORK);
    }

    #[test]
    fn nothing_of_the_message_is_in_debug_output() {
        let message = sanitize(
            "<style>.secret{color:red}</style><p title=secret>secret",
            &Policy::default(),
        );
        assert!(message.css().contains("secret"));
        assert!(!format!("{message:?}").contains("secret"));
        assert_eq!(
            message.html(),
            "<style>.secret{color:red}</style><my-mail-body><p>secret</p></my-mail-body>"
        );
    }

    #[test]
    fn pictures_in_the_html_share_the_messages_room() {
        use base64::Engine as _;
        let picture = |side: u32| {
            let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
            bytes.extend([side.to_be_bytes(), side.to_be_bytes()].concat());
            let bytes = base64::engine::general_purpose::STANDARD.encode(bytes);
            format!("data:image/png;base64,{bytes}")
        };
        let shown = |html: &str| {
            let safe = sanitize(html, &Policy::default());
            let all = safe.html();
            (all.matches("data:image").count(), safe.report().data_pixels)
        };
        let left_out = |html: &str| sanitize(html, &Policy::default()).report().data_left_out;
        let bomb = picture(22_000);
        // It is too large by itself, not one of too many.
        assert!(!left_out(&format!("<img src='{bomb}'>")));
        let one = format!("<img src='{}'>", picture(8000));
        assert!(!left_out(&one.repeat(2)) && left_out(&one.repeat(3)));
        assert_eq!(shown(&format!("<img src='{bomb}'>")), (0, 0));
        assert_eq!(
            shown(&format!("<p style='background:url({bomb})'>x")),
            (0, 0)
        );
        // Eight of 64 million pixels, in every place a picture can have, and then a small one.
        let (large, small) = (picture(8000), picture(10));
        let html = format!(
            "<style>p{{background:url({large})}}</style><p style='background-image:url({large})'>x</p>\
             <table background='{large}'><tr><td>y</table>{}<img src='{small}'>",
            format!("<img src='{large}'>").repeat(5)
        );
        let (count, pixels) = shown(&html);
        assert_eq!((count, pixels), (2, 2 * 64_000_000), "the room is full");
        let html = format!("<img src='{large}'><img src='{large}'>").replacen(&large, &small, 1);
        assert_eq!(shown(&html), (2, 64_000_100));
    }
}
