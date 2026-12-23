//! The elements of a plain message: one that stands on the theme's ground (ARCHITECTURE §7.2). As with
//! its styles, there is a short list of what cannot draw, and everything else puts it on white paper.
//! Quotes are kept as quotes and get a line of ours, whatever line their sender gave them.

use html5ever::Attribute;

use crate::css::{Drawn, Plain, is_a_links_own, is_the_texts_own};
use crate::dom::{Node, NodeData, NodeId};
use crate::names::attribute_allowed;
use crate::write::dimension;

/// The widest padding and spacing of a table's cells, in pixels.
const WIDEST_SPACING: f64 = 40.0;

/// The longest name in front of what it names (`From:`), in bytes, and how far it is looked for.
const LONGEST_LABEL: usize = 60;
const NODES_TO_A_LABEL: usize = 64;

/// Whether a message with this element can be plain. Not here: pictures, which can show anything, `hr`,
/// `mark`, which browsers fill, and the parts of tables that are no plain cells.
fn is_plain(element: &str) -> bool {
    !matches!(
        element,
        "caption" | "col" | "colgroup" | "hr" | "img" | "mark" | "rp" | "rt" | "ruby"
    )
}

/// Whether an element is a table or a part of one.
pub(crate) fn is_of_a_table(element: &str) -> bool {
    matches!(
        element,
        "table" | "tbody" | "td" | "tfoot" | "th" | "thead" | "tr"
    )
}

/// What an element is written as in a plain message; `None` when it is not on the list. `style` is what
/// it says of itself, `in_cell` whether it stands in a table, and `answers` whether what is in it is the
/// head of a message that was answered.
pub(crate) fn element(
    name: &'static str,
    style: &Plain,
    in_cell: bool,
    answers: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if !is_plain(name) {
        return None;
    }
    // Quotes in cells would put our lines beside each other.
    let quote = || (!in_cell).then_some("blockquote");
    match (name, style.line) {
        ("div" | "blockquote", Some(Drawn::Left | Drawn::Right)) => quote(),
        // Outlook's line above it goes; the names and the date below it say the same.
        ("div", Some(Drawn::Top)) => answers().then_some(name),
        (_, Some(_)) => None,
        // How Gmail and others move text to the right.
        ("blockquote", None) if style.without_border => Some("div"),
        ("blockquote", None) => quote(),
        (_, None) => Some(name),
    }
}

/// Whether what starts with the node `first` begins with a name in bold (`From:`, in any language), as the
/// head of a message does that was answered.
pub(crate) fn starts_with_a_label(nodes: &[Node], first: Option<NodeId>) -> bool {
    let mut next: Vec<(NodeId, bool)> = first.map(|first| (first, false)).into_iter().collect();
    for _ in 0..NODES_TO_A_LABEL {
        let Some((id, bold)) = next.pop() else {
            return false;
        };
        let node = &nodes[id];
        next.extend(node.next.map(|sibling| (sibling, bold)));
        match &node.data {
            NodeData::Text(text) => {
                let text = text.trim();
                if !text.is_empty() {
                    return bold && text.len() <= LONGEST_LABEL && text.ends_with(':');
                }
            }
            NodeData::Element { .. } => {
                let bold = bold || matches!(node.html_name(), Some("b" | "strong"));
                next.extend(node.first_child.map(|child| (child, bold)));
            }
            NodeData::Document | NodeData::Ignored => {}
        }
    }
    false
}

/// Whether an attribute (not `style`) is kept in a plain message; `None` when it is not on the list.
pub(crate) fn attribute(element: &str, attr: &Attribute, in_link: bool) -> Option<bool> {
    let name = &*attr.name.local;
    if !attribute_allowed(element, name) {
        // It is never written, or changes nothing that is seen (`role`).
        return Some(true);
    }
    let value = attr.value.trim().to_ascii_lowercase();
    let is_length = |most: f64| dimension(&value).is_some_and(|length| length <= most);
    match (element, name) {
        ("table", "align") => (value == "center").then_some(true),
        (
            _,
            "align" | "class" | "clear" | "colspan" | "datetime" | "dir" | "face" | "headers"
            | "href" | "id" | "lang" | "name" | "reversed" | "rowspan" | "scope" | "start"
            | "title" | "type" | "valign" | "value",
        )
        | ("font", "size") => Some(true),
        ("font", "color") => {
            let bare = value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit());
            let value = if bare { format!("#{value}") } else { value };
            (is_the_texts_own(&value) || (in_link && is_a_links_own(&value))).then_some(false)
        }
        ("table", "border") => is_length(0.0).then_some(true),
        ("table", "cellpadding" | "cellspacing") => is_length(WIDEST_SPACING).then_some(true),
        ("table", "width") => (value == "100%").then_some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use html5ever::{LocalName, QualName, ns};

    use super::*;
    use crate::names::ALLOWED_ELEMENTS;
    use crate::parse;
    use crate::policy::Limits;
    use crate::report::LimitsReached;

    #[test]
    fn elements_that_draw_are_not_plain() {
        let style = Plain::default();
        let beyond: Vec<_> = ALLOWED_ELEMENTS
            .iter()
            .filter(|name| element(name, &style, false, || true).is_none())
            .copied()
            .collect();
        assert_eq!(
            beyond,
            [
                "caption", "col", "colgroup", "hr", "img", "mark", "rp", "rt", "ruby"
            ]
        );
    }

    #[test]
    fn a_line_beside_text_makes_a_quote_of_ours() {
        let with = |line, without_border| Plain {
            line,
            without_border,
            ..Plain::default()
        };
        let of =
            |name, line, in_cell, answers| element(name, &with(line, false), in_cell, || answers);
        for name in ["div", "blockquote"] {
            for line in [Drawn::Left, Drawn::Right] {
                assert_eq!(of(name, Some(line), false, false), Some("blockquote"));
                assert_eq!(of(name, Some(line), true, false), None);
            }
            assert_eq!(of(name, Some(Drawn::Bottom), false, true), None);
        }
        assert_eq!(of("p", Some(Drawn::Left), false, false), None);
        assert_eq!(of("div", Some(Drawn::Top), false, true), Some("div"));
        assert_eq!(of("div", Some(Drawn::Top), false, false), None);
        assert_eq!(of("p", Some(Drawn::Top), false, true), None);
        assert_eq!(of("blockquote", None, false, false), Some("blockquote"));
        assert_eq!(of("blockquote", None, true, false), None);
        let indented = with(None, true);
        assert_eq!(
            element("blockquote", &indented, true, || false),
            Some("div")
        );
    }

    #[test]
    fn the_head_of_an_answered_message_is_known_by_its_first_name() {
        let limits = Limits::default();
        let starts = |html: &str| {
            let mut reached = LimitsReached::default();
            let mut work = limits.max_work;
            let nodes =
                parse::parse(html, &limits, &mut reached, &mut work).expect("a few elements");
            let body = nodes
                .iter()
                .position(|node| node.html_name() == Some("body"));
            starts_with_a_label(&nodes, body.and_then(|body| nodes[body].first_child))
        };
        for html in [
            "<b>From:</b> Sam",
            " <p class=MsoNormal>\n<b><span lang=EN>Kimden:</span></b> Sam",
            "<div><font><strong>Von: </strong></font></div>",
        ] {
            assert!(starts(html), "{html}");
        }
        for html in [
            "",
            "From: Sam",
            "<b>Pictures blocked</b>",
            "<p>Hello <b>From:</b>",
            &format!("<b>{}:</b>", "x".repeat(LONGEST_LABEL)),
            &format!("{}<b>From:</b>", "<br>".repeat(NODES_TO_A_LABEL)),
        ] {
            assert!(!starts(html), "{html}");
        }
    }

    #[test]
    fn attributes_that_draw_or_measure_are_not_plain() {
        let of = |element: &str, name: &str, value: &str| {
            let attr = Attribute {
                name: QualName::new(None, ns!(), LocalName::from(name)),
                value: value.into(),
            };
            attribute(
                element,
                &attr,
                element == "font" && value.starts_with("blue"),
            )
        };
        for (element, name, value) in [
            ("table", "border", "0"),
            ("table", "cellpadding", "8"),
            ("table", "width", "100%"),
            ("table", "align", "Center"),
            ("td", "colspan", "2"),
            ("td", "valign", "top"),
            ("font", "size", "+1"),
            ("a", "target", "_blank"),
            ("div", "align", "right"),
            ("p", "role", "presentation"),
        ] {
            assert_eq!(of(element, name, value), Some(true), "{element} {name}");
        }
        assert_eq!(of("font", "color", "#000000"), Some(false));
        assert_eq!(of("font", "color", "000000"), Some(false));
        assert_eq!(of("font", "color", "blue"), Some(false));
        for (element, name, value) in [
            ("table", "border", "1"),
            ("table", "border", ""),
            ("table", "frame", "box"),
            ("table", "rules", "all"),
            ("table", "cellspacing", "600"),
            ("table", "cellspacing", "x"),
            ("table", "width", "600"),
            ("table", "align", "left"),
            ("table", "bgcolor", "white"),
            ("table", "background", "cid:a"),
            ("table", "height", "9"),
            ("td", "width", "0"),
            ("td", "nowrap", ""),
            ("tr", "bgcolor", "red"),
            ("font", "color", "red"),
            ("p", "hidden", ""),
        ] {
            assert_eq!(of(element, name, value), None, "{element} {name}");
        }
    }
}
