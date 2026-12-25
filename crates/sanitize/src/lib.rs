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
pub use css::Shown;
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

    /// The same text for somebody else's eyes: `None` when it takes too long to tell what of it is seen, or when it is longer than
    /// `most` bytes. Rules that only some screens follow hide nothing.
    #[must_use]
    pub fn text_that_is_seen(&self, most: usize) -> Option<String> {
        let html = self.html();
        let mut work = parse::MAX_WORK;
        let reached = &mut LimitsReached::default();
        let nodes = parse::parse(&html, &self.policy.limits, reached, &mut work)?;
        write::certain(&nodes, html.len(), &self.policy, most)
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

/// What is seen of the text that stands directly in each element of a message, in their order, the body first. It is the check
/// that decides what is [read aloud](Sanitized::read_aloud): text counts as unseen only when that is certain.
///
/// `html` is a sanitised message, its style sheet first ([`Sanitized::html`]). Rules that only some screens follow may show
/// something and hide nothing: leave out those that do not count. Reading takes about as long as sanitising did.
#[must_use]
pub fn shown(html: &str, policy: &Policy) -> Vec<Shown> {
    // It was parsed before, at no less cost.
    let mut work = u64::MAX;
    let reached = &mut LimitsReached::default();
    parse::parse(html, &policy.limits, reached, &mut work)
        .map(|nodes| write::shown(&nodes, html.len(), policy))
        .unwrap_or_default()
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
            "<p style='font:0/0 a'>x</p>",
            "<div style='font-size:0'><p style='font-size:2em'>x</p></div>",
            "<div style='background:#fff none;color:#fff'>x</div>",
            "<div style='background-image:url(cid:a);background:#fff;color:#fff'>x</div>",
            "<div style='max-height:0;overflow:hidden;padding:0'>x</div>",
            // White in other words.
            "<p style='color:hsl(0 0% 100%)'>x</p>",
            "<p style='color:hsla(120, 50%, 100%, 1)'>x</p>",
            "<p style='color:rgb(100% 100% 100%)'>x</p>",
            "<p style='color:rgba(255,255,255,.99)'>x</p>",
            // What was said before counts when a browser refuses what comes after.
            "<p style='color:#fff;color:#fff bogus'>x</p>",
            "<p style='font-size:0;font-size:-5px'>x</p>",
            "<p style='font:0 a;font:14px'>x</p>",
            "<div style='height:0;height:-1px;overflow:hidden'>x</div>",
            // Room enough for its words.
            "<div style='background:#000'><div style='background:#fff;width:300px;color:#fff'>x</div></div>",
            "<div style='background:#000'><div style='background:none 0 0 no-repeat #fff;color:#fff'>x</div></div>",
            // The cells have a ground of their own, whatever their column has.
            "<table><col bgcolor=black><tr><td bgcolor=white><p style='color:#fff'>x</table>",
            "<div style='max-height:0;overflow:hidden'><img alt=x src=cid:a></div>",
            "<img alt=x src=cid:a width=1 height=1>",
        ] {
            let safe = sanitize(html, &Policy::default());
            assert_eq!(safe.read_aloud(1000).text, "", "{html} as {}", safe.html());
        }
    }

    #[test]
    fn what_may_be_seen_is_read_aloud() {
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
            "<div style='font-size:0'><p style='font-size:14px'>o</p></div>",
            "<div style='font-size:0'><p style='font-size:1rem'>o</p></div>",
            "<div style='height:0;min-height:20px;overflow:hidden'>o</div>",
            "<div style='height:0;padding:20px;overflow:hidden'>o</div>",
            "<div style='width:0;flex:1;overflow:hidden'>o</div>",
            "<div style='display:table-cell;width:1px;overflow:hidden'>o</div>",
            "<style>p{max-height:0;overflow:hidden}p.b{max-height:none}</style><p class=b>o</p>",
            "<style>p{color:#fff}p.b{color:inherit}</style><p class=b>o</p>",
            "<style>p{color:#fff}p:first-child{color:#000}</style><p>o</p>",
            "<style>p{display:none}p:not(.c){display:block}</style><p>o</p>",
            "<style>p{color:#fff}td > p + p{color:#000}</style><table><tr><td><p></p><p>o</p></table>",
            "<style>td{background:#fff}td.b{background:none;color:#fff}</style>\
             <table bgcolor=#000000><tr><td class=b>o</table>",
            "<div style='background-image:url(cid:a);background-color:#fff;color:#fff'>o</div>",
            "<p style='color:#fff;text-shadow:0 0 2px #000'>o</p>",
            // Sizes that do not come from what is around.
            "<div style='font-size:0'><font size=7>o</font></div>",
            "<div style='font-size:0'><font size='+3'>o</font></div>",
            "<div style='font-size:2px'><h1>o</h1></div>",
            "<div style='font-size:2.6px'><big>o</big></div>",
            "<p style='font-size:.1em'>o</p>",
            // A picture has neither a size of text nor its colour.
            "<div style='font-size:0'><img alt=o src=cid:a></div>",
            "<div style='color:#fff'><img alt=o src=cid:a></div>",
            // Grounds that come from elsewhere than a box around the text.
            "<table><col bgcolor=black><tr><td style='color:#fff'>o</table>",
            "<table><colgroup><col style='background:#000'></colgroup><tr><td style='color:#fff'>o</table>",
            "<style>col{background:#000}</style><table><col><tr><td style='color:#fff'>o</table>",
            "<table><tr><td background=cid:a style='color:#fff'>o</table>",
            "<div style='box-shadow:inset 0 0 0 100px #000;color:#fff'>o</div>",
            "<div style='box-shadow:0 0 0 100px #000'></div><p style='color:#fff'>o</p>",
            "<div style='outline:60px solid #000'></div><p style='color:#fff'>o</p>",
            "<a href=https://example.com/ style='color:#fff;border:30px solid #06c'>o</a>",
            "<div style='color:#fff'><mark><p style='background:#fff'>o</p></mark></div>",
            // The text stands outside the box whose ground it would have.
            "<div style='background:#000'><div style='background:#fff;color:#fff;height:5px'>o</div></div>",
            "<div style='background:#000'><div style='background:#fff;color:#fff;text-indent:300px;width:200px'>o</div></div>",
            "<table bgcolor=black><tr style='text-indent:-30px;color:#000'><td style='background:#fff'><td>o</table>",
            "<div style='background:#000'><div style='background:#fff;color:#fff;background-clip:content-box'>o</div></div>",
            "<div style='background:#000'><span style='background:#fff'><p style='color:#fff'>o</p></span></div>",
            "<div style='width:10px;color:#fff;border:30px solid #000'><div style='border:30px solid #000'>o</div></div>",
            "<table bgcolor=white><tr bgcolor=black style='display:inline'><td><p style='color:#000'>o</table>",
        ] {
            assert_is_read_aloud(html);
        }
    }

    #[test]
    fn what_a_browser_refuses_or_cannot_hold_hides_nothing() {
        for html in [
            // What is hidden paints no ground for what is visible in it.
            "<div style='background:#000'><div style='background:#fff;visibility:hidden'>\
             <p style='visibility:visible;color:#fff'>o</p></div></div>",
            "<div style='background:#000'><div style='visibility:hidden'><div style='background:#fff'>\
             <p style='visibility:visible;color:#fff'>o</p></div></div></div>",
            // What a browser refuses says nothing.
            "<p style='font:0'>o</p>",
            "<p style='font:0px'>o</p>",
            "<p style='font:-1px Arial'>o</p>",
            "<p style='font:0 14px Arial'>o</p>",
            "<p style='font:0/bogus a'>o</p>",
            "<p style='font:0/inherit a'>o</p>",
            "<p style='font-size:-1px'>o</p>",
            "<p style='font-size:-5%'>o</p>",
            "<p style='font-size:-2em'>o</p>",
            "<div style='width:-1px;overflow:hidden'>o</div>",
            "<div style='max-height:-5px;overflow:hidden'>o</div>",
            "<div style='width:0;overflow:hidden bogus'>o</div>",
            "<div style='width:0;overflow:bogus'>o</div>",
            "<div style='height:0;padding:20px;padding:-1px;overflow:hidden'>o</div>",
            "<p style='background:#000;background:#fff bogus;color:#fff'>o</p>",
            "<p style='background:#000;background:#fff #fff;color:#fff'>o</p>",
            "<p style='background:#000;background-color:#fff #fff;color:#fff'>o</p>",
            "<p style='color:rgb(100%,255,255)'>o</p>",
            "<p style='color:rgb(255/255/255)'>o</p>",
            "<p style='color:rgb(255 255 100%)'>o</p>",
            "<p style='color:hsl(0,0,100)'>o</p>",
            "<p style='color:hsl(0 0 100)'>o</p>",
            "<p style='color:#fff;box-shadow:inset 0 0 0 99px #000;box-shadow:0 0 bogus'>o</p>",
            "<p style='background:#000'><font color=fff style='background:#000'>o</font></p>",
            // Words that run out of a box that is too narrow for them.
            "<div style='background:#000'><div style='background:#fff;width:30px;color:#fff'>ooooooooooooo</div></div>",
            "<div style='background:#000'><div style='background:#fff;width:5%;color:#fff'>ooooooooooooo</div></div>",
            "<div style='background:#000'><div style='background:#fff;max-width:60px;color:#fff'>ooooooooooooo</div></div>",
            "<div style='background:#000'><div style='background:#fff;margin-right:90%;color:#fff'>ooooooooooooo</div></div>",
            "<table bgcolor=black><tr><td><table bgcolor=white width=20 style='table-layout:fixed'>\
             <tr><td style='color:#fff'>ooooooooooooo</table></table>",
            "<table bgcolor=black><tr><td style='background:#fff;border-radius:50%;color:#fff'>o</table>",
            "<div style='box-shadow:0 0 0 20px #000'></div><p style='color:#fff'>o</p>",
            "<div style='box-shadow:0 20px 0 0 #000'></div><p style='color:#fff'>o</p>",
            "<p style='background:currentcolor;color:#fff'>o</p>",
            "<p style='color:hsl(0 0% 50%)'>o</p>",
            "<p style='color:rgb(255 255 255 / 40%)'>o</p>",
        ] {
            assert_is_read_aloud(html);
        }
    }

    /// Of `html`, which has no other letters than `o`.
    fn assert_is_read_aloud(html: &str) {
        let safe = sanitize(html, &Policy::default());
        let text = safe.read_aloud(1000).text;
        assert!(!text.is_empty(), "{html} as {}", safe.html());
        assert_eq!(text.trim_matches('o'), "", "{html}");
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

    #[test]
    fn each_element_is_told_with_its_reason() {
        let of = |html: &str| {
            shown(
                &sanitize(html, &Policy::default()).html(),
                &Policy::default(),
            )
        };
        let html = "<p style='color:#fff'>a<b style='color:red'>b</b></p><img src=cid:a><br>\
                    <div style='font-size:0'>c</div><p>d";
        assert_eq!(
            of(html),
            [
                Shown::Seen,
                Shown::SameColour,
                Shown::Seen,
                Shown::Seen,
                Shown::Seen,
                Shown::Hidden,
                Shown::Seen
            ]
        );
        assert_eq!(of("<body style='color:white'>x"), [Shown::SameColour]);
        assert_eq!(of(""), [Shown::Seen]);
        // What some screens follow may show something, and hides nothing.
        let on = |rule: &str| {
            of(&format!(
                "<style>p{{color:#fff}}@media (min-width:900px){{{rule}}}</style><p>x</p>"
            ))[1]
        };
        assert_eq!(on("p{color:#000}"), Shown::Seen);
        assert_eq!(on("p{display:none}"), Shown::SameColour);
    }

    #[test]
    fn what_takes_too_long_to_tell_says_so() {
        let html = format!(
            "<style>{}</style>{}{}",
            ".a .a .a .a .b{color:#fff}".repeat(2000),
            "<div class=a>".repeat(200),
            (0..2000).fold(String::new(), |all, n| all
                + &format!("<b class='b x{n}'>o</b> "))
        );
        let safe = sanitize(&html, &Policy::default());
        let shown = shown(&safe.html(), &Policy::default());
        assert_eq!(shown.last(), Some(&Shown::TooMuchWork));
        assert_eq!(safe.text_that_is_seen(1 << 20), None);
    }

    #[test]
    fn the_text_that_is_seen_has_all_of_it_and_nothing_else() {
        let of = |html: &str, most| sanitize(html, &Policy::default()).text_that_is_seen(most);
        let html = "<p>a</p><p style='color:#fff'>x</p><p style='color:#ccc'>b</p>";
        assert_eq!(of(html, 3).as_deref(), Some("a\nb"));
        assert_eq!(of(html, 2), None, "not the half of it");
        let html = "<style>p{color:#fff}@media (max-width:600px){p{color:#000}}</style><p>o</p>";
        assert_eq!(of(html, 9).as_deref(), Some("o"));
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
        // With every rule looked at it would be hidden: that it is read shows that the counting ended.
        let text = safe.read_aloud(200_000).text;
        assert!(text.contains('o'), "given up, so read");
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
