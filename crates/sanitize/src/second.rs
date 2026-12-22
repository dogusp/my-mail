//! The second opinion: ammonia, a sanitiser written and reviewed by others, reads our result with
//! the same allow-list. It has nothing to remove when our own writer did its work; should the
//! writer have a mistake ammonia's own rules catch, what ammonia leaves is what is used.

use std::borrow::Cow;
use std::sync::LazyLock;

use ammonia::{Builder, UrlRelative};

use crate::names::{ALLOWED_ELEMENTS, BODY_ELEMENT, element_attributes, global_attributes};
use crate::urls::CID_SCHEME;

static AMMONIA: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut builder = Builder::empty();
    builder
        .tags(
            ALLOWED_ELEMENTS
                .iter()
                .copied()
                .chain([BODY_ELEMENT])
                .collect(),
        )
        .clean_content_tags(["script", "style"].into())
        .generic_attributes(global_attributes().iter().copied().collect())
        .add_generic_attributes(&["aria-hidden", "role"])
        .tag_attributes(
            ALLOWED_ELEMENTS
                .iter()
                .map(|name| (*name, element_attributes(name).iter().copied().collect()))
                .collect(),
        )
        .add_tag_attributes("a", &["rel"])
        .link_rel(None)
        .url_schemes(["http", "https", "mailto", "data", CID_SCHEME].into())
        .url_relative(UrlRelative::Custom(Box::new(place_in_message)));
    builder
});

/// Keeps `#name` and no other relative address.
fn place_in_message(url: &str) -> Option<Cow<'_, str>> {
    url.starts_with('#').then_some(Cow::Borrowed(url))
}

/// What ammonia leaves of a sanitised body.
pub(crate) fn clean(body: &str) -> String {
    let joined = join_text(body);
    if AMMONIA.clean(&joined).to_string() == joined {
        return body.to_owned();
    }
    AMMONIA.clean(body).to_string()
}

/// The body with text that reaches ammonia in one piece.
///
/// The tokenizer starts a new piece of text at every character reference and line feed, and
/// ammonia's tree takes quadratic time to put many pieces together. Neither is ever markup, so in
/// text a reference loses its `&` to a letter that means nothing, and a line feed becomes the other
/// white space, a space. Only the four references our writer uses in text are changed: should a
/// mistake of the writer make an attribute look like text here, none of them can hide a scheme.
fn join_text(body: &str) -> String {
    let mut joined = String::with_capacity(body.len() + body.len() / 8);
    for part in body.split_inclusive('>') {
        let (text, tag) = part.split_at(part.find('<').unwrap_or(part.len()));
        let mut rest = text;
        while let Some(at) = rest.find(['&', '\n']) {
            let (before, found) = rest.split_at(at);
            joined.push_str(before);
            joined.push(if found.starts_with('\n') {
                ' '
            } else if ["&amp;", "&lt;", "&gt;", "&nbsp;"]
                .iter()
                .any(|reference| found.starts_with(reference))
            {
                '\u{e000}'
            } else {
                '&'
            });
            // Both are one byte long.
            rest = &found[1..];
        }
        joined.push_str(rest);
        joined.push_str(tag);
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_form_is_left_as_it_is() {
        for body in [
            "<my-mail-body class=\"x\" style=\"color:red\"><p align=\"left\">a &amp; b&nbsp;&lt;</p></my-mail-body>",
            "<my-mail-body><a href=\"https://example.com/?a&amp;b\" rel=\"noopener noreferrer\">x</a><a href=\"#x\">y</a></my-mail-body>",
            "<my-mail-body><img src=\"my-mail-cid:a\" alt=\"&quot;\"><td>x</td></my-mail-body>",
        ] {
            let body = body.replace(
                "<td>x</td>",
                "<table role=\"none\"><tbody><tr><td>x</td></tr></tbody></table>",
            );
            assert_eq!(clean(&body), body);
        }
    }

    #[test]
    fn text_is_joined_and_tags_are_left_alone() {
        for (body, joined) in [
            (
                "a&amp;b\n&lt;&gt;&nbsp;",
                "a\u{e000}amp;b \u{e000}lt;\u{e000}gt;\u{e000}nbsp;",
            ),
            (
                "<p title=\"a&amp;\nb\">x&amp;</p>\n",
                "<p title=\"a&amp;\nb\">x\u{e000}amp;</p> ",
            ),
            // Not something the writer writes: ammonia must see it.
            ("&colon;&", "&colon;&"),
            ("a<p", "a<p"),
            ("", ""),
        ] {
            assert_eq!(join_text(body), joined);
        }
    }

    #[test]
    fn a_message_ammonia_changes_keeps_its_text() {
        assert_eq!(
            clean("<p onclick=\"x\">a &amp;\n&lt;</p>"),
            "<p>a &amp;\n&lt;</p>"
        );
        assert_eq!(clean("<pre>\n\na</pre>"), "<pre>\n\na</pre>");
    }

    #[test]
    fn what_we_would_never_write_is_removed() {
        for (html, left) in [
            ("<p onclick=\"x\">a</p>", "<p>a</p>"),
            ("<script>x</script><style>y</style>b", "b"),
            ("<a href=\"javascript:x\">a</a>", "<a>a</a>"),
            ("<a href=\"/x\">a</a>", "<a>a</a>"),
            ("<svg><p>a</p></svg>", "<p>a</p>"),
            ("<img src=\"file:///x\">", "<img>"),
        ] {
            assert_eq!(clean(html), left, "{html}");
        }
    }
}
