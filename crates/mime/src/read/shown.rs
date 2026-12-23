//! Which pictures of a message its HTML shows.
//!
//! A picture that counts as shown is not listed as a file, so only what a browser would load counts: the
//! source of a picture and a background, not a mention in the text, in a comment or anywhere else in a tag.

use std::collections::HashSet;

use percent_encoding::percent_decode_str;

/// Elements whose content is text, whatever it looks like.
const RAW: [&str; 8] = [
    "script", "style", "title", "textarea", "xmp", "iframe", "noembed", "noframes",
];

/// The Content-IDs of the pictures `html` shows. An address written in an unusual way is missed, and its
/// picture is then a file.
pub(super) fn shown_ids(html: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            let Some(end) = comment.find("-->") else {
                break;
            };
            rest = &comment[end..];
            continue;
        }
        if !rest.starts_with(|first: char| first.is_ascii_alphabetic()) {
            continue;
        }
        let is_end = |c: char| c.is_ascii_whitespace() || matches!(c, '/' | '>');
        let (name, after) = rest.split_at(rest.find(is_end).unwrap_or(rest.len()));
        rest = attributes(after, |attribute, value| {
            let is = |name: &str| attribute.eq_ignore_ascii_case(name);
            let has_source = ["img", "image", "input"]
                .iter()
                .any(|tag| name.eq_ignore_ascii_case(tag));
            if has_source && is("src") || is("background") {
                ids.extend(id(value));
            } else if has_source && is("srcset") {
                let sources = value.split(',').map(str::trim_start);
                ids.extend(sources.filter_map(|source| id(source.split_whitespace().next()?)));
            } else if is("style") {
                for url in value.split('(').skip(1) {
                    let url = url.split(')').next().unwrap_or_default();
                    let url = url.replace("&quot;", "\"");
                    ids.extend(id(url.trim().trim_matches(['"', '\''])));
                }
            }
        });
        if RAW.iter().any(|raw| name.eq_ignore_ascii_case(raw)) {
            rest = after_text_of(name, rest);
        }
    }
    ids
}

/// Gives `each` the attributes of a tag, from after its name; gives what follows the tag.
fn attributes<'a>(mut rest: &'a str, mut each: impl FnMut(&str, &'a str)) -> &'a str {
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if let Some(after) = rest.strip_prefix('>') {
            return after;
        }
        if rest.is_empty() {
            return rest;
        }
        // A `=` at the start belongs to the name.
        let end = rest
            .char_indices()
            .find(|(at, c)| {
                *at > 0 && *c == '=' || c.is_ascii_whitespace() || matches!(c, '/' | '>')
            })
            .map_or(rest.len(), |(at, _)| at);
        let (name, after) = rest.split_at(end);
        let after = after.trim_ascii_start();
        let Some(value) = after.strip_prefix('=') else {
            rest = after;
            each(name, "");
            continue;
        };
        let value = value.trim_ascii_start();
        let (value, after) = if let Some(quote @ ('"' | '\'')) = value.chars().next() {
            let Some(split) = value[1..].split_once(quote) else {
                // The tag never ends, and a browser shows none of it.
                return "";
            };
            split
        } else {
            let end = value.find(|c: char| c.is_ascii_whitespace() || c == '>');
            value.split_at(end.unwrap_or(value.len()))
        };
        each(name, value);
        rest = after;
    }
}

/// What follows the text of the element `name`.
fn after_text_of<'a>(name: &str, text: &'a str) -> &'a str {
    for (at, _) in text.match_indices("</") {
        let after = &text[at + 2..];
        if after
            .get(..name.len())
            .is_some_and(|own| own.eq_ignore_ascii_case(name))
        {
            return after;
        }
    }
    ""
}

/// The Content-ID in the address `cid:…`.
fn id(url: &str) -> Option<String> {
    let url = url.trim();
    let scheme = url.get(..4)?;
    if !scheme.eq_ignore_ascii_case("cid:") {
        return None;
    }
    let id = url[4..].replace("&amp;", "&");
    let id = percent_decode_str(&id).decode_utf8().ok()?;
    (!id.is_empty()).then(|| id.into_owned())
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_picture_that_is_shown_is_found() {
        for (html, expected) in [
            ("<img src=\"cid:q\">", "q"),
            ("<IMG alt='a > b' SRC = CID:q>", "q"),
            ("<img src=cid:q/>", "q/"),
            ("<img/src='cid:a%40b&amp;c'/>", "a@b&c"),
            ("<table background=cid:q>", "q"),
            ("<p style=\"background:url(cid:q)\">", "q"),
            ("<p style=\"background:url( 'cid:q' )\">", "q"),
            ("<p style='background:url(&quot;cid:q&quot;)'>", "q"),
            ("<img srcset=\"https://example.com/a 1x, cid:q 2x\">", "q"),
            ("<title>a</title><img src=cid:q>", "q"),
            ("1 < 2 <!-- x --><img = src=cid:q", "q"),
        ] {
            assert_eq!(
                shown_ids(html),
                HashSet::from([expected.to_owned()]),
                "{html}"
            );
        }
    }

    #[test]
    fn a_picture_that_is_only_named_is_not() {
        for html in [
            "<!-- cid:q -->",
            "<!-- <img src=\"cid:q\"> -->",
            "<!-- <img src=\"cid:q\">",
            "see \"cid:q\"",
            "<p title=\"cid:q\">",
            "<a href=\"cid:q\">",
            "<iframe src=\"cid:q\"></iframe>",
            "<img alt=\"src=cid:q\">",
            "<title><img src=cid:q></title>",
            "<textarea><img src=cid:q>",
            "<img src=\"cid:q",
            "<img src=\"xcid:q\"><img src=\"cid:\"><img src>",
            "</img src=cid:q>",
        ] {
            assert_eq!(shown_ids(html), HashSet::new(), "{html}");
        }
    }

    proptest! {
        #[test]
        fn any_html_is_read(html in "(<img |src=|cid:|<!--|-->|</?title>|style=|url\\(|[<>\"'=/ aé&]){0,40}") {
            let _ = shown_ids(&html);
        }
    }
}
