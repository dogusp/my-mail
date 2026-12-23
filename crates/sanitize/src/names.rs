//! The allow-list of HTML: which elements and attributes a message keeps. One table serves our
//! own writer and ammonia's configuration, so the two cannot disagree.

/// The element that holds the message in the result and stands in for its `<body>`. The name is
/// ours, so no selector of a message matches it by accident, and `body` in a selector weighs the
/// same in the cascade once it is replaced by this name.
pub const BODY_ELEMENT: &str = "my-mail-body";

/// Ids, classes and anchor names that start with this (in any case) belong to my-mail and are
/// removed from messages.
const RESERVED_PREFIX: &str = "my-mail-";

/// Elements a message keeps, with the attributes [`attribute_allowed`] lets through: everything
/// presentational that mail uses, nothing that runs, loads, submits or embeds.
///
/// Left out on purpose, so replaced by their content: `details` and `summary` (opening one would
/// load the pictures inside and tell the sender), `bdo` (it shows text backwards, so a link can
/// read as another address), `picture` (its `img` stays, see [`dropped_with_content`] for
/// `source`), and everything unknown, such as Outlook's `o:p`.
pub(crate) const ALLOWED_ELEMENTS: &[&str] = &[
    "a",
    "abbr",
    "acronym",
    "address",
    "article",
    "aside",
    "b",
    "bdi",
    "big",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "dfn",
    "dir",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "font",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "wbr",
];

/// Elements removed together with everything inside them: they run code, load or embed other
/// documents, take input, or hold text that is not part of the message. SVG and `MathML` are removed
/// whole wherever they appear (they are not in this table, which is for HTML's own elements):
/// both have scripts, links and animated attributes of their own, and they are what
/// most published sanitiser bypasses are built on.
const DROPPED_WITH_CONTENT: &[&str] = &[
    "applet",
    "area",
    "audio",
    "base",
    "basefont",
    "bgsound",
    "canvas",
    "datalist",
    "embed",
    "frame",
    "frameset",
    "head",
    "iframe",
    "input",
    "keygen",
    "link",
    "meta",
    "meter",
    "noembed",
    "noframes",
    "object",
    "optgroup",
    "option",
    "param",
    "plaintext",
    "progress",
    "script",
    "select",
    "source",
    "style",
    "template",
    "textarea",
    "title",
    "track",
    "video",
    "xmp",
];

/// Attributes every allowed element may keep. `role` and `aria-*` are not here: they change what a
/// screen reader says without changing what is seen, so a message could tell its reader another
/// link target or play an alert of the application (`aria-hidden` and `role="presentation"`, which
/// mail does use, are handled on their own by the writer).
const GLOBAL_ATTRIBUTES: &[&str] = &["align", "class", "dir", "hidden", "id", "lang", "style"];

/// Attributes particular elements may keep, besides the global ones.
const ELEMENT_ATTRIBUTES: &[(&str, &[&str])] = &[
    ("a", &["href", "name"]),
    ("abbr", &["title"]),
    ("acronym", &["title"]),
    ("br", &["clear"]),
    ("col", &["bgcolor", "span", "valign", "width"]),
    ("colgroup", &["bgcolor", "span", "valign", "width"]),
    ("dfn", &["title"]),
    ("font", &["color", "face", "size"]),
    ("hr", &["color", "noshade", "size", "width"]),
    (
        "img",
        &[
            "alt", "border", "height", "hspace", "src", "vspace", "width",
        ],
    ),
    ("li", &["type", "value"]),
    ("ol", &["reversed", "start", "type"]),
    (
        "table",
        &[
            "background",
            "bgcolor",
            "border",
            "bordercolor",
            "cellpadding",
            "cellspacing",
            "frame",
            "height",
            "rules",
            "width",
        ],
    ),
    ("tbody", &["bgcolor", "valign"]),
    ("td", CELL_ATTRIBUTES),
    ("tfoot", &["bgcolor", "valign"]),
    ("th", CELL_ATTRIBUTES),
    ("thead", &["bgcolor", "valign"]),
    ("time", &["datetime"]),
    ("tr", &["background", "bgcolor", "height", "valign"]),
    ("ul", &["type"]),
];

const CELL_ATTRIBUTES: &[&str] = &[
    "background",
    "bgcolor",
    "colspan",
    "headers",
    "height",
    "nowrap",
    "rowspan",
    "scope",
    "valign",
    "width",
];

/// The name of an element the message keeps, or `None` when it is not one.
pub(crate) fn allowed_element(name: &str) -> Option<&'static str> {
    let index = ALLOWED_ELEMENTS.binary_search(&name).ok()?;
    Some(ALLOWED_ELEMENTS[index])
}

/// Whether `name` is removed with its content.
pub(crate) fn dropped_with_content(name: &str) -> bool {
    DROPPED_WITH_CONTENT.binary_search(&name).is_ok()
}

/// The attributes `element` may keep besides the global ones.
pub(crate) fn element_attributes(element: &str) -> &'static [&'static str] {
    ELEMENT_ATTRIBUTES
        .iter()
        .find(|(name, _)| *name == element)
        .map_or(&[], |(_, attributes)| attributes)
}

/// The attributes every element may keep.
pub(crate) fn global_attributes() -> &'static [&'static str] {
    GLOBAL_ATTRIBUTES
}

/// Whether `element` may keep the attribute `attribute`.
pub(crate) fn attribute_allowed(element: &str, attribute: &str) -> bool {
    GLOBAL_ATTRIBUTES.contains(&attribute) || element_attributes(element).contains(&attribute)
}

/// Attributes that are read besides those that are kept: they say what an element is or what it
/// would have loaded.
const OTHER_ATTRIBUTES: &[&str] = &[
    "archive",
    "aria-hidden",
    "code",
    "codebase",
    "content",
    "data",
    "encoding",
    "http-equiv",
    "media",
    "poster",
    "rel",
    "role",
    "srcset",
    "text",
    "type",
    "xlink:href",
];

/// Whether anything looks at an attribute of this name, on any element.
pub(crate) fn attribute_is_read(name: &str) -> bool {
    GLOBAL_ATTRIBUTES.contains(&name)
        || OTHER_ATTRIBUTES.contains(&name)
        || ELEMENT_ATTRIBUTES
            .iter()
            .any(|(_, attributes)| attributes.contains(&name))
}

/// Elements written without an end tag.
pub(crate) fn is_void(element: &str) -> bool {
    matches!(element, "br" | "col" | "hr" | "img" | "wbr")
}

/// Whether a height is no more than the least an element has: a table grows with what is in it, and a
/// picture has nothing in it.
pub(crate) fn grows(name: &str) -> bool {
    matches!(
        name,
        "img"
            | "table"
            | "tbody"
            | "thead"
            | "tfoot"
            | "tr"
            | "td"
            | "th"
            | "col"
            | "colgroup"
            | "hr"
    )
}

/// Elements that start on a line of their own in the text of a message ([`plain_text`]'s way of reading
/// it).
pub const LINE_ELEMENTS: [&str; 34] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "center",
    "dd",
    "dir",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "table",
    "tr",
    "ul",
];

/// Whether an element starts on a line of its own.
pub(crate) fn is_block(element: &str) -> bool {
    LINE_ELEMENTS.contains(&element)
}

/// Whether an id, a class or an anchor name is one of ours.
pub(crate) fn is_reserved(value: &str) -> bool {
    value
        .trim()
        .get(..RESERVED_PREFIX.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(RESERVED_PREFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tables_are_sorted_and_disjoint() {
        assert!(ALLOWED_ELEMENTS.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(
            DROPPED_WITH_CONTENT
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
        for name in ALLOWED_ELEMENTS {
            assert!(!dropped_with_content(name), "{name}");
        }
        for (element, _) in ELEMENT_ATTRIBUTES {
            assert!(allowed_element(element).is_some(), "{element}");
        }
    }

    #[test]
    fn nothing_that_runs_or_loads_is_allowed() {
        for element in [
            "applet", "audio", "base", "bdo", "body", "button", "canvas", "details", "dialog",
            "embed", "form", "frame", "head", "html", "iframe", "input", "link", "marquee", "math",
            "meta", "noscript", "object", "picture", "script", "select", "source", "style", "svg",
            "template", "textarea", "title", "video",
        ] {
            assert!(allowed_element(element).is_none(), "{element}");
        }
        for (element, attributes) in ELEMENT_ATTRIBUTES {
            for attribute in attributes.iter().chain(GLOBAL_ATTRIBUTES) {
                assert!(!attribute.starts_with("on"), "{element} {attribute}");
                assert!(
                    !matches!(
                        *attribute,
                        "action"
                            | "autofocus"
                            | "cite"
                            | "contenteditable"
                            | "data"
                            | "formaction"
                            | "ping"
                            | "popover"
                            | "poster"
                            | "srcdoc"
                            | "srcset"
                            | "tabindex"
                            | "target"
                            | "usemap"
                    ),
                    "{element} {attribute}"
                );
            }
        }
    }

    #[test]
    fn attributes_are_allowed_per_element() {
        assert!(attribute_allowed("a", "href"));
        assert!(!attribute_allowed("img", "href"));
        assert!(attribute_allowed("img", "src"));
        assert!(!attribute_allowed("img", "srcset"));
        assert!(attribute_allowed("td", "background"));
        assert!(!attribute_allowed("span", "background"));
        assert!(attribute_allowed("span", "style"));
        assert!(!attribute_allowed("span", "aria-label"));
        assert!(!attribute_allowed("a", "title"));
        assert!(attribute_allowed("abbr", "title"));
        assert!(!attribute_allowed("unknown", "href"));
        assert_eq!(element_attributes("unknown"), [""; 0]);
    }

    #[test]
    fn our_ids_are_reserved() {
        assert!(is_reserved(BODY_ELEMENT));
        assert!(is_reserved(" MY-MAIL-anything"));
        assert!(is_reserved("my-mail-"));
        assert!(!is_reserved("my-mail"));
        assert!(!is_reserved("mymail-body"));
        assert!(!is_reserved(""));
        assert!(!is_reserved("ç"));
    }

    #[test]
    fn void_and_block_elements_are_known() {
        assert!(is_void("img") && is_void("br") && !is_void("p"));
        assert!(is_block("p") && is_block("tr") && !is_block("span"));
    }
}
