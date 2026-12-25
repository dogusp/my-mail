//! What pasting and copying in the editor does (ARCHITECTURE §9.7), without Qt: what is on the
//! clipboard goes through `my-mail-compose` before it reaches the document, and what leaves the
//! document is the HTML a message would have, not Qt's.

use my_mail_compose::{Fragment, PictureSource, link_target};

/// The most HTML that is read on Qt's thread; with more, only the words are pasted.
const MAX_PASTED_HTML: usize = 1024 * 1024;

/// How the editor's own pictures are called in its text.
const PICTURE_NAME: &str = "image://compose/";

/// What the clipboard holds.
#[derive(Default, Clone)]
pub(crate) struct Clipboard {
    /// What our own editor put there, as its HTML. Another program can write that too, so it is
    /// trusted no more than the rest.
    pub(crate) own: String,
    /// Another program's HTML.
    pub(crate) html: String,
    /// Plain text.
    pub(crate) text: String,
    /// Whether there is a picture.
    pub(crate) picture: bool,
    /// Whether there are files, and nothing but files of this computer.
    pub(crate) files: bool,
}

/// What to do with it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Paste {
    /// Put this HTML in; it is `my-mail-compose`'s own.
    Html(String),
    /// Put this text in, with the format typing has there.
    Text(String),
    /// Put the picture in: the draft takes it.
    Picture,
    /// Attach the files: the draft takes them.
    Files,
    /// Insert these words, which may be none: the rest of what was copied is too long to be taken.
    Part(String),
    /// There is nothing to paste.
    Nothing,
}

/// Decides what pasting `clipboard` does. `plain` is "Paste as plain text"; `has_picture` says
/// whether the text can show the picture of a name.
pub(crate) fn paste(
    clipboard: &Clipboard,
    plain: bool,
    has_picture: impl Fn(&str) -> bool,
) -> Paste {
    let text = Fragment::from_text(&clipboard.text);
    if plain {
        return words(&text);
    }
    if clipboard.files {
        return Paste::Files;
    }
    let small = |html: &str| !html.is_empty() && html.len() <= MAX_PASTED_HTML;
    if small(&clipboard.own)
        && let Ok(converted) = Fragment::from_editor(&clipboard.own, |name| {
            picture_source(name).filter(|_| has_picture(name))
        })
        && !converted.fragment.is_empty()
    {
        return Paste::Html(for_editor(&converted.fragment));
    }
    // A picture copied in a browser comes with HTML that only points at it.
    if clipboard.picture && text.is_empty() {
        return Paste::Picture;
    }
    let mut is_part = [&clipboard.own, &clipboard.html]
        .iter()
        .any(|html| html.len() > MAX_PASTED_HTML);
    if small(&clipboard.html) {
        let pasted = Fragment::from_paste(&clipboard.html);
        if !pasted.fragment.is_empty() && !pasted.is_cut {
            return Paste::Html(for_editor(&pasted.fragment));
        }
        is_part |= pasted.is_cut;
    }
    if is_part {
        return Paste::Part(text.text().to_owned());
    }
    words(&text)
}

fn words(text: &Fragment) -> Paste {
    if text.is_empty() {
        Paste::Nothing
    } else {
        Paste::Text(text.text().to_owned())
    }
}

/// What copying puts on the clipboard: the HTML and the text a message would have. `None` when the
/// selection is longer than a message can be.
pub(crate) fn copy(own: &str) -> Option<(String, String)> {
    let fragment = Fragment::from_editor(own, picture_source).ok()?.fragment;
    Some((fragment.html().to_owned(), fragment.text().to_owned()))
}

/// What our editor wrote, as it is given to one again. `None` when it is longer than a message can be.
pub(crate) fn editor_html(own: &str) -> Option<String> {
    let converted = Fragment::from_editor(own, picture_source).ok()?;
    Some(for_editor(&converted.fragment))
}

/// The picture a name in the editor stands for.
fn picture_source(name: &str) -> Option<PictureSource> {
    let id = name.strip_prefix(PICTURE_NAME)?;
    (!id.is_empty()).then(|| PictureSource::Inline(id.to_owned()))
}

fn for_editor(fragment: &Fragment) -> String {
    fragment.for_editor(|picture| match picture {
        PictureSource::Inline(id) => format!("{PICTURE_NAME}{id}"),
        // Nothing here makes one; without a name nothing is asked for.
        PictureSource::Remote(_) => String::new(),
    })
}

/// The address to offer for a new link when `text` is on the clipboard: only what is plainly a web
/// address, so that a word that merely has a dot in it is not offered.
pub(crate) fn offered_link(text: &str) -> Option<String> {
    let text = text.trim();
    let start = text.get(..8).unwrap_or(text).to_ascii_lowercase();
    let plainly = ["http://", "https://", "www."]
        .iter()
        .any(|prefix| start.starts_with(prefix));
    if !plainly || text.contains(char::is_whitespace) {
        return None;
    }
    link_target(text)
}

/// A link as it is shown: without what says nothing to a reader.
pub(crate) fn shown_link(target: &str) -> &str {
    let shown = ["https://", "http://", "mailto:"]
        .iter()
        .find_map(|scheme| target.strip_prefix(scheme))
        .unwrap_or(target);
    shown.strip_suffix('/').unwrap_or(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_editor_wrote_goes_back_into_one() {
        let own =
            "<p>one <b>two</b> <img src=\"image://compose/part/a%40b\"></p><script>x</script>";
        let html = editor_html(own).expect("it is short");
        assert!(
            html.contains("two") && html.contains("image://compose/part/a%40b"),
            "{html}"
        );
        assert!(!html.contains("script"), "{html}");
        assert_eq!(
            editor_html(&html).as_deref(),
            Some(&*html),
            "the same the next time"
        );
        assert_eq!(editor_html(&"x".repeat(64 * 1024 * 1024)), None);
    }

    fn clip(html: &str, text: &str) -> Clipboard {
        Clipboard {
            html: html.to_owned(),
            text: text.to_owned(),
            ..Clipboard::default()
        }
    }

    fn pasted(clipboard: &Clipboard) -> Paste {
        paste(clipboard, false, |_| false)
    }

    #[test]
    fn words_that_stand_for_more_say_so() {
        let long = format!("<p>one</p>{}", " ".repeat(MAX_PASTED_HTML));
        let part = |text: &str| Paste::Part(text.to_owned());
        // Also when there are none.
        assert_eq!(pasted(&clip(&long, "")), part(""));
        // Short enough to be read, with more in it than can be.
        let deep = "<p>x</p>".repeat(110_000);
        assert_eq!(pasted(&clip(&deep, "one")), part("one"));
        // Nothing is missing of words that were all there is, or all that was wanted.
        assert_eq!(pasted(&clip("", "one")), Paste::Text("one".to_owned()));
        assert_eq!(
            pasted(&clip("<p></p>", "one")),
            Paste::Text("one".to_owned())
        );
        assert_eq!(
            paste(&clip(&long, "one"), true, |_| false),
            Paste::Text("one".to_owned())
        );
        // The picture is whole, whatever comes with it.
        let picture = Clipboard {
            picture: true,
            ..clip(&long, "")
        };
        assert_eq!(pasted(&picture), Paste::Picture);
    }

    #[test]
    fn structure_stays_and_everything_else_goes() {
        let html = "<p onclick=\"x()\" style=\"font-family:Papyrus;font-size:30px;\">one <b>two</b> \
                    <a href=\"javascript:alert(1)\">bad</a> <a href=\"https://example.com/\">good</a></p>\
                    <ul><li>item</li></ul><script>steal()</script>\
                    <img src=\"https://example.com/pixel.png\"><iframe src=\"https://example.com\"></iframe>";
        let Paste::Html(html) = pasted(&clip(html, "one two")) else {
            panic!("HTML is pasted")
        };
        for kept in [
            "one ",
            "two",
            "<li",
            "https://example.com/\"",
            "good",
            "bad",
        ] {
            assert!(html.contains(kept), "{kept} in {html}");
        }
        for gone in [
            "onclick",
            "Papyrus",
            "30px",
            "javascript",
            "steal",
            "<img",
            "iframe",
            "pixel",
        ] {
            assert!(!html.contains(gone), "{gone} in {html}");
        }
    }

    #[test]
    fn plain_text_is_pasted_as_it_is() {
        let both = clip("<b>bold</b>", "a <b> & c\nd");
        assert_eq!(
            paste(&both, true, |_| false),
            Paste::Text("a <b> & c\nd".to_owned())
        );
        assert_eq!(pasted(&clip("", "a\tb")), Paste::Text("a    b".to_owned()));
        // HTML with nothing in it: the words are used.
        assert_eq!(
            pasted(&clip("<script>x</script>", "words")),
            Paste::Text("words".to_owned())
        );
    }

    #[test]
    fn huge_html_gives_its_words() {
        let html = format!("<p>{}</p>", "x".repeat(MAX_PASTED_HTML));
        assert_eq!(pasted(&clip(&html, "x")), Paste::Part("x".to_owned()));
        // Our own text the same.
        let own = Clipboard {
            own: html,
            text: "y".to_owned(),
            ..Clipboard::default()
        };
        assert_eq!(pasted(&own), Paste::Part("y".to_owned()));
    }

    #[test]
    fn pictures_and_files_are_the_drafts() {
        let picture = Clipboard {
            picture: true,
            html: "<img src=\"https://example.com/a.png\">".to_owned(),
            ..Clipboard::default()
        };
        assert_eq!(pasted(&picture), Paste::Picture);
        // A piece of a document that also offers a picture of itself is text.
        let document = Clipboard {
            picture: true,
            ..clip("<b>table</b>", "table")
        };
        assert!(matches!(pasted(&document), Paste::Html(_)));
        let files = Clipboard {
            files: true,
            ..clip("", "/home/a/b.pdf")
        };
        assert_eq!(pasted(&files), Paste::Files);
        assert_eq!(
            paste(&files, true, |_| false),
            Paste::Text("/home/a/b.pdf".to_owned())
        );
        assert_eq!(pasted(&Clipboard::default()), Paste::Nothing);
        assert_eq!(paste(&picture, true, |_| false), Paste::Nothing);
    }

    #[test]
    fn our_own_text_keeps_the_pictures_the_text_has() {
        let own = Clipboard {
            own: "<p>x<img src=\"image://compose/a@b\" width=\"10\" height=\"5\"></p>".to_owned(),
            text: "x".to_owned(),
            ..Clipboard::default()
        };
        let Paste::Html(known) = paste(&own, false, |name| name == "image://compose/a@b") else {
            panic!("HTML is pasted")
        };
        assert!(known.contains("src=\"image://compose/a@b\""), "{known}");
        let Paste::Html(unknown) = pasted(&own) else {
            panic!("HTML is pasted")
        };
        assert!(!unknown.contains("<img"), "{unknown}");
        // Written by somebody else, it can bring nothing in.
        let forged = Clipboard {
            own: "<p>x<img src=\"file:///etc/passwd\"><img src=\"https://example.com/p\"><script>y</script></p>"
                .to_owned(),
            ..Clipboard::default()
        };
        let Paste::Html(html) = paste(&forged, false, |_| true) else {
            panic!("HTML is pasted")
        };
        assert!(
            !html.contains("img") && !html.contains("script") && !html.contains("file:"),
            "{html}"
        );
    }

    #[test]
    fn copying_gives_what_a_message_would_have() {
        let own = "<html><head><style>p { x }</style></head><body style=\"font-family:'Ubuntu Sans'\">\
                   <p style=\"margin-left:40px; margin-right:40px;\">q <img src=\"image://compose/a\"></p></body></html>";
        let (html, text) = copy(own).expect("short enough");
        assert!(
            html.contains("<blockquote") && html.contains("cid:a"),
            "{html}"
        );
        assert!(
            !html.contains("Ubuntu") && !html.contains("image://"),
            "{html}"
        );
        assert!(text.contains('q'), "{text}");
        assert!(copy(&"x".repeat(my_mail_compose::MAX_EDITOR_BYTES + 1)).is_none());
    }

    #[test]
    fn only_web_addresses_are_offered() {
        assert_eq!(
            offered_link(" https://example.com/a ").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(
            offered_link("WWW.example.com").as_deref(),
            Some("https://www.example.com/")
        );
        for text in [
            "",
            "readme.md",
            "https://a b",
            "javascript:x",
            "ööööööö",
            "someone@example.com",
        ] {
            assert_eq!(offered_link(text), None, "{text}");
        }
    }

    #[test]
    fn links_are_shown_short() {
        for (target, shown) in [
            (
                "https://wiki.example.com/runbook",
                "wiki.example.com/runbook",
            ),
            ("http://example.com/", "example.com"),
            ("mailto:a@example.com", "a@example.com"),
            ("", ""),
        ] {
            assert_eq!(shown_link(target), shown);
        }
    }
}
