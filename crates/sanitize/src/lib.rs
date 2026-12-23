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
mod policy;
mod report;
mod second;
mod text;
mod urls;
mod write;

use std::fmt;

pub use links::{ChosenLink, Link};
pub use names::{BODY_ELEMENT, LINE_ELEMENTS};
pub use page::{Colour, PageColours};
pub use picture::{
    Format, MAX_MESSAGE_PIXELS, MAX_PIXELS, MAX_SIDE, Picture, PictureProblem, PictureRoom,
};
pub use policy::{Limits, Policy, RemoteContent};
pub use report::{LimitsReached, RemoteFound, Report};
pub use urls::{CID_SCHEME, content_id_of, is_public_address, remote_picture_url};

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
    let (written, remote, ground) =
        markup(&html[..end], policy, &mut limits).unwrap_or_else(|| {
            // What the attempt ran into is not true of the text.
            limits = LimitsReached {
                input: limits.input,
                markup: true,
                ..LimitsReached::default()
            };
            let nodes = flat::text_only(&html[..end], &policy.limits, &mut limits);
            let text = write::write(&nodes, end, policy, false, &mut limits);
            (text, RemoteFound::default(), Ground::default())
        });
    let sanitized = Sanitized {
        body: written.body,
        css: written.css,
        policy: *policy,
        report: Report {
            remote,
            inline_parts: written.found.inline_parts,
            data_pixels: written.found.data_pixels,
            links: written.links.into_iter().map(Link::from).collect(),
            sets_colours: ground.sets_colours,
            draws_boxes: ground.draws_boxes,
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

/// What decides whether a message stands on the theme's ground or on paper.
#[derive(Default)]
struct Ground {
    sets_colours: bool,
    draws_boxes: bool,
}

/// The message with its markup, the remote content it wanted and what decides its ground; `None`
/// when that takes too much work or does not settle.
fn markup(
    html: &str,
    policy: &Policy,
    limits: &mut LimitsReached,
) -> Option<(Written, RemoteFound, Ground)> {
    let mut work = policy.limits.max_work;
    let first = round(html, policy, false, limits, &mut work)?;
    // What the message wanted is only visible now; in later rounds it is gone.
    let remote = first.found.remote;
    let ground = Ground {
        sets_colours: first.found.sets_colours,
        draws_boxes: first.found.draws_boxes(),
    };
    let last = settle(first, policy, limits, &mut work)?;
    Some((last, remote, ground))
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
        let bomb = picture(22_000);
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
