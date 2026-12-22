//! Parsing a message with html5ever under limits that keep the work proportional to the input.
//!
//! The parser is the one browsers' standard describes, so the tree is the one the viewer would
//! build. It is always run in standards mode, since that is how the result is shown. Between the
//! tokenizer and the tree builder sits [`Filter`], which holds back tokens: tags nested too deep
//! (the tree builder walks its stack of open elements for most tokens, so an unbounded stack
//! costs quadratic time), end tags that end nothing (the tree builder would look through all open
//! elements for each), everything after too many elements, comments, and `<frameset>`, which would
//! replace the message by an empty frame page. What is left is measured: the tree builder has a
//! budget of steps, and a message that needs more is not parsed (the caller shows its text).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use html5ever::TokenizerResult;
use html5ever::buffer_queue::BufferQueue;
use html5ever::interface::{Tracer, TreeSink as _};
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{
    EndTag, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::{LocalName, local_name};

use crate::dom::{Dom, Node, NodeId};
use crate::guard::AttributeGuard;
use crate::names::attribute_is_read;
use crate::policy::Limits;
use crate::report::LimitsReached;

/// How much text the tokenizer is given at once.
const CHUNK: usize = 1024;

/// Elements whose content the tokenizer reads as text. They hold no elements, so they are never
/// held back: the tokenizer must be told to switch.
const RAW_TEXT: &[&str] = &[
    "iframe",
    "noembed",
    "noframes",
    "plaintext",
    "script",
    "style",
    "textarea",
    "title",
    "xmp",
];

/// How much the tree builder may do for one message in all its rounds, in the steps of
/// [`Dom::work`]. A thread of 1500 replies needs a twentieth of it in each of its two or three
/// rounds; messages made to be slow reach it within a second.
pub(crate) const MAX_WORK: u64 = 40_000_000;

/// Parses `html`, noting the limits it ran into. `None` when it takes more than `work`, from which
/// what it took is subtracted.
pub(crate) fn parse(
    html: &str,
    limits: &Limits,
    reached: &mut LimitsReached,
    work: &mut u64,
) -> Option<Vec<Node>> {
    build(html, limits, reached, work, true)
}

/// [`parse`]; tests also ask for the tree without leaving out end tags that end nothing.
fn build(
    html: &str,
    limits: &Limits,
    reached: &mut LimitsReached,
    work: &mut u64,
    skip_end_tags: bool,
) -> Option<Vec<Node>> {
    let builder = TreeBuilder::new(
        Dom::new(),
        TreeBuilderOpts {
            // `<noscript>` holds markup: the viewer runs no scripts.
            scripting_enabled: false,
            ..TreeBuilderOpts::default()
        },
    );
    let filter = Filter {
        builder,
        // The parser creates elements the message does not keep (`html`, `head`, dropped ones) and
        // the writer has its own, exact limit.
        max_elements: limits.max_elements.saturating_mul(2).saturating_add(16),
        // The stack holds html, body and our container too, and the list of open formatting
        // elements is counted with it.
        max_open: limits.max_depth.saturating_mul(2).saturating_add(16),
        max_work: *work,
        skip_end_tags,
        open_estimate: Cell::new(0),
        open_changed: Cell::new(false),
        held_back: RefCell::new(HashMap::new()),
        formatting: RefCell::new(HashMap::new()),
        too_deep: Cell::new(false),
        too_many: Cell::new(false),
        too_slow: Cell::new(false),
        produced_token: Cell::new(false),
    };
    let filter = read(filter, html, reached);
    reached.depth |= filter.too_deep.get();
    reached.elements |= filter.too_many.get();
    *work = work.saturating_sub(filter.builder.sink.work());
    (!filter.too_slow.get()).then(|| filter.builder.sink.finish())
}

/// What takes the tokens of a message.
pub(crate) trait Reader: TokenSink {
    /// Whether nothing more needs to be read.
    fn is_done(&self) -> bool;

    /// Whether the tokenizer produced anything since the last time this was asked.
    fn take_produced(&self) -> bool;
}

/// Gives `html` to `reader`, token by token, without the attributes a tag has too many of.
pub(crate) fn read<R: Reader>(reader: R, html: &str, reached: &mut LimitsReached) -> R {
    let tokenizer = Tokenizer::new(reader, TokenizerOpts::default());
    let input = BufferQueue::default();
    // Standards mode: the tree builder ignores every document type after the first.
    feed(&tokenizer, &input, "<!DOCTYPE html>");

    let mut guard = AttributeGuard::new();
    let mut rest = html;
    while !rest.is_empty() && !tokenizer.sink.is_done() {
        let (mut chunk, mut after) = rest.split_at(rest.floor_char_boundary(CHUNK));
        if let Some(cut) = guard.read(chunk) {
            chunk = &chunk[..cut];
            after = tag_end(&rest[cut..]);
            reached.attributes = true;
        }
        tokenizer.sink.take_produced();
        feed(&tokenizer, &input, chunk);
        guard.next_chunk(tokenizer.sink.take_produced());
        rest = after;
    }
    tokenizer.end();
    tokenizer.sink
}

fn feed<R: Reader>(tokenizer: &Tokenizer<R>, input: &BufferQueue, text: &str) {
    if text.is_empty() {
        return;
    }
    input.push_back(StrTendril::from_slice(text));
    // The tokenizer stops at the end of a `<script>` and at a `<meta charset>`; neither means
    // anything here.
    while !matches!(tokenizer.feed(input), TokenizerResult::Done) {}
}

/// The rest of the text from the end of the tag that is open at its start: from the next `>`,
/// with the `-` and `!` in front of it, which end a comment if this was one after all.
fn tag_end(text: &str) -> &str {
    text.find('>').map_or("", |end| {
        &text[text[..end].trim_end_matches(['-', '!']).len()..]
    })
}

/// Counts the handles it is shown.
struct Count(Cell<usize>);

impl Tracer for Count {
    type Handle = NodeId;

    fn trace_handle(&self, _node: &NodeId) {
        self.0.set(self.0.get() + 1);
    }
}

/// See the [module documentation](self).
struct Filter {
    builder: TreeBuilder<NodeId, Dom>,
    max_elements: usize,
    /// The most open elements and open formatting elements together.
    max_open: usize,
    /// The most work the tree builder may do.
    max_work: u64,
    /// Whether end tags that end nothing are left out.
    skip_end_tags: bool,
    /// At least as many as are open.
    open_estimate: Cell<usize>,
    /// Whether something closed or opened since the estimate was exact.
    open_changed: Cell<bool>,
    /// Start tags held back, by name: as many end tags of that name are held back too, so they do
    /// not close something else.
    held_back: RefCell<HashMap<LocalName, usize>>,
    /// Start tags of formatting elements without the end tags since, by name. Such an element stays
    /// in the list of those to open again after it was closed, until its own end tag.
    formatting: RefCell<HashMap<LocalName, usize>>,
    too_deep: Cell<bool>,
    too_many: Cell<bool>,
    too_slow: Cell<bool>,
    /// Whether the tokenizer produced anything from the current chunk.
    produced_token: Cell<bool>,
}

impl Filter {
    /// Whether another element may be opened.
    fn may_open(&self) -> bool {
        if self.open_estimate.get() < self.max_open {
            return true;
        }
        if self.open_changed.replace(false) {
            let count = Count(Cell::new(0));
            self.builder.trace_handles(&count);
            self.open_estimate.set(count.0.get());
        }
        self.open_estimate.get() < self.max_open
    }

    /// Whether a tag is held back.
    fn holds_back(&self, tag: &Tag) -> bool {
        if matches!(&*tag.name, "frameset" | "frame") {
            return true;
        }
        match tag.kind {
            StartTag => {
                if RAW_TEXT.contains(&&*tag.name) || self.may_open() {
                    return false;
                }
                self.too_deep.set(true);
                if !is_never_closed(&tag.name) {
                    *self
                        .held_back
                        .borrow_mut()
                        .entry(tag.name.clone())
                        .or_default() += 1;
                }
                true
            }
            EndTag => match self.held_back.borrow_mut().get_mut(&tag.name) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    true
                }
                _ => self.skip_end_tags && !self.may_end(&tag.name),
            },
        }
    }

    /// Whether an end tag can change anything.
    fn may_end(&self, name: &LocalName) -> bool {
        const HEADINGS: [LocalName; 6] = [
            local_name!("h1"),
            local_name!("h2"),
            local_name!("h3"),
            local_name!("h4"),
            local_name!("h5"),
            local_name!("h6"),
        ];
        let dom = &self.builder.sink;
        // Any end tag ends a column group; and in a template, whose content is not shown, there are
        // parts of tables without a table. Neither is worth more than the bound on the work.
        if dom.may_be_open(&local_name!("colgroup")) || dom.may_be_open(&local_name!("template")) {
            return true;
        }
        match &**name {
            // These two make an element where none is open; the others move the parser on.
            "p" | "br" | "head" | "body" | "html" | "form" => true,
            // Any of them ends any other.
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                HEADINGS.iter().any(|name| dom.may_be_open(name))
            }
            _ => {
                dom.may_be_open(name)
                    || self
                        .formatting
                        .borrow()
                        .get(name)
                        .is_some_and(|count| *count > 0)
            }
        }
    }

    /// Notes a formatting element's tag that the tree builder is given.
    fn note_formatting(&self, tag: &Tag) {
        if !is_formatting(&tag.name) {
            return;
        }
        let mut formatting = self.formatting.borrow_mut();
        let count = formatting.entry(tag.name.clone()).or_default();
        if tag.kind == StartTag {
            *count += 1;
            // It is compared with those that are open, attribute by attribute.
            let attributes = tag.attrs.len() as u64;
            self.builder
                .sink
                .add_work(self.open_estimate.get() as u64 * (2 + 6 * attributes));
        } else {
            *count = count.saturating_sub(1);
        }
    }
}

/// Elements the parser opens again when a block ended them.
fn is_formatting(name: &str) -> bool {
    matches!(
        name,
        "a" | "b"
            | "big"
            | "code"
            | "em"
            | "font"
            | "i"
            | "nobr"
            | "s"
            | "small"
            | "strike"
            | "strong"
            | "tt"
            | "u"
    )
}

/// Elements that have no end tag.
fn is_never_closed(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "image"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

impl TokenSink for Filter {
    type Handle = NodeId;

    fn process_token(&self, mut token: Token, line: u64) -> TokenSinkResult<NodeId> {
        if matches!(token, Token::ParseError(_)) {
            return TokenSinkResult::Continue;
        }
        self.produced_token.set(true);
        match &mut token {
            Token::EOFToken => {}
            _ if self.is_done() => return TokenSinkResult::Continue,
            Token::CommentToken(_) => return TokenSinkResult::Continue,
            Token::TagToken(tag) => {
                if self.holds_back(tag) {
                    return TokenSinkResult::Continue;
                }
                // What nobody looks at only takes room.
                tag.attrs.retain(|attr| attribute_is_read(&attr.name.local));
                self.note_formatting(tag);
                self.open_changed.set(true);
            }
            _ => {}
        }
        let before = self.builder.sink.elements();
        let result = self.builder.process_token(token, line);
        let after = self.builder.sink.elements();
        // Each new element can be open and in the list of formatting elements.
        self.open_estimate.set(
            self.open_estimate
                .get()
                .saturating_add((after - before) * 2),
        );
        if after != before {
            self.open_changed.set(true);
        }
        if after >= self.max_elements {
            self.too_many.set(true);
        }
        if self.builder.sink.work() > self.max_work {
            self.too_slow.set(true);
        }
        result
    }

    fn end(&self) {
        self.builder.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.builder
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

impl Reader for Filter {
    fn is_done(&self) -> bool {
        self.too_many.get() || self.too_slow.get()
    }

    fn take_produced(&self) -> bool {
        self.produced_token.replace(false)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::dom::{DOCUMENT, NodeData};

    /// The tree as nested brackets: `p(b('text'))`.
    fn brackets(nodes: &[Node], id: NodeId, out: &mut String) {
        let mut next = nodes[id].first_child;
        while let Some(id) = next {
            match &nodes[id].data {
                NodeData::Element { name, .. } => {
                    out.push_str(&name.local);
                    out.push('(');
                    brackets(nodes, id, out);
                    out.push(')');
                }
                NodeData::Text(text) => out.push_str(text),
                NodeData::Document | NodeData::Ignored => out.push('#'),
            }
            next = nodes[id].next;
        }
    }

    fn tree(html: &str, limits: &Limits) -> (String, LimitsReached) {
        let mut reached = LimitsReached::default();
        let mut work = MAX_WORK;
        let nodes = parse(html, limits, &mut reached, &mut work).unwrap();
        let mut out = String::new();
        brackets(&nodes, DOCUMENT, &mut out);
        (out, reached)
    }

    fn body(html: &str) -> String {
        let (tree, reached) = tree(html, &Limits::default());
        assert_eq!(reached, LimitsReached::default());
        tree.strip_prefix("html(head()body(")
            .and_then(|tree| tree.strip_suffix("))"))
            .unwrap_or(&tree)
            .to_owned()
    }

    #[test]
    fn a_message_is_parsed_in_standards_mode() {
        // In quirks mode the table would stay inside the paragraph.
        let expected = "p(x)table(tbody(tr(td(y))))";
        assert_eq!(body("<p>x<table><td>y"), expected);
        let old = "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 3.2//EN\"><p>x<table><td>y";
        assert_eq!(body(old), expected);
    }

    #[test]
    fn frames_do_not_replace_the_message() {
        assert_eq!(body("<frameset><frame src=x></frameset><p>x"), "p(x)");
    }

    #[test]
    fn noscript_holds_markup_and_templates_nothing() {
        assert_eq!(
            body("<p><noscript><b>x</b></noscript>"),
            "p(noscript(b(x)))"
        );
        assert_eq!(body("<p><template><b>x</b></template>y"), "p(template()y)");
        assert_eq!(body("<p>x<!-- x -->y"), "p(xy)");
        assert_eq!(
            body("<p><script>1</script>x<meta charset=utf-8>y"),
            "p(script(1)xmeta()y)"
        );
    }

    #[test]
    fn deep_nesting_is_flattened_and_its_text_kept() {
        let limits = Limits {
            max_depth: 4,
            ..Limits::default()
        };
        let depth = 100;
        let html = format!(
            "{}x<style>a</style>{}<p>after",
            "<div>".repeat(depth),
            "</div>".repeat(depth)
        );
        let (tree, reached) = tree(&html, &limits);
        assert!(reached.depth);
        let open = tree.matches("div(").count();
        assert!((4..=24).contains(&open), "{open}");
        // The end tags of what was held back close nothing else.
        assert!(tree.ends_with(")p(after)))"), "{tree}");
        assert!(tree.contains("xstyle(a)"));
        // Elements that are never closed hold back no end tags.
        let html = format!("{}<br><img>x", "<div>".repeat(depth));
        assert!(!super::tests::tree(&html, &limits).0.contains("br("));
    }

    #[test]
    fn parsing_stops_after_too_many_elements() {
        let limits = Limits {
            max_elements: 10,
            ..Limits::default()
        };
        let (tree, reached) = tree(&"<p>x</p>".repeat(1000), &limits);
        assert!(reached.elements);
        assert!(tree.matches("p(").count() < 40);
    }

    #[test]
    fn a_tag_with_too_many_attributes_is_cut_at_its_end() {
        use std::fmt::Write as _;
        let mut html = String::from("<p>before<i");
        for n in 0..20_000 {
            write!(html, " a{n}=\"{n}\"").unwrap();
        }
        html.push_str(">inside</i>after");
        let mut reached = LimitsReached::default();
        let nodes = parse(
            &html,
            &Limits::default(),
            &mut reached,
            &mut MAX_WORK.clone(),
        )
        .unwrap();
        assert!(reached.attributes);
        // None of them is one that is looked at.
        assert!(nodes.iter().all(|node| node.attrs().is_empty()));
        assert_eq!(
            tree(&html, &Limits::default()).0,
            "html(head()body(p(beforei(inside)after)))"
        );
        // The same without an end: the tag is not one.
        assert_eq!(tag_end("a b c"), "");
        assert_eq!(tag_end("a b --> c"), "--> c");
        assert_eq!(tag_end("a b --!> c"), "--!> c");
    }

    #[test]
    fn a_comment_that_looks_like_a_large_tag_still_ends() {
        let html = format!("<p>x<!-- <a{} -->y", " b".repeat(5000));
        assert_eq!(tree(&html, &Limits::default()).0, "html(head()body(p(xy)))");
    }

    #[test]
    fn work_is_bounded_and_counted() {
        let html = format!("{}{}", "<span>".repeat(500), "<p></p>".repeat(1000));
        let mut reached = LimitsReached::default();
        let mut work = MAX_WORK;
        assert!(parse(&html, &Limits::default(), &mut reached, &mut work).is_some());
        let used = MAX_WORK - work;
        assert!(used > 500_000, "{used}");
        let mut work = used / 2;
        assert!(parse(&html, &Limits::default(), &mut reached, &mut work).is_none());
        assert_eq!(work, 0);
    }

    #[test]
    fn ordinary_mail_is_far_from_the_bound() {
        let gmail = include_str!("../tests/corpus/mail/gmail.html");
        let newsletter = include_str!("../tests/corpus/mail/newsletter.html");
        let (reply, _) = gmail.split_once("<u></u>").unwrap();
        for html in [reply.repeat(1500), newsletter.repeat(300)] {
            let mut work = MAX_WORK;
            let mut reached = LimitsReached::default();
            assert!(parse(&html, &Limits::default(), &mut reached, &mut work).is_some());
            let share = MAX_WORK / (MAX_WORK - work);
            // Three rounds are usual.
            assert!(share > 10, "{share}");
        }
    }

    #[test]
    fn end_tags_that_end_nothing_take_no_work() {
        for tag in ["x", "b", "a", "li", "h1", "td", "table", "select", "script"] {
            let work_of = |count: usize| {
                let html = format!(
                    "{}{}",
                    "<span>".repeat(500),
                    format!("</{tag}>").repeat(count)
                );
                let mut work = MAX_WORK;
                parse(
                    &html,
                    &Limits::default(),
                    &mut LimitsReached::default(),
                    &mut work,
                );
                MAX_WORK - work
            };
            assert_eq!(work_of(0), work_of(1000), "{tag}");
        }
    }

    #[test]
    fn any_end_tag_ends_a_column_group() {
        assert_eq!(
            body("<table><colgroup></div><col>"),
            "table(colgroup()colgroup(col()))"
        );
        assert_eq!(
            body("<table><colgroup></h1><col>"),
            "table(colgroup()colgroup(col()))"
        );
    }

    #[test]
    fn end_tags_in_a_template_are_kept() {
        assert_eq!(
            tree(
                "<template><tbody><svg><template></table></template><form>",
                &Limits::default()
            )
            .0,
            "html(head(template())body(form()))"
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(ProptestConfig::default().cases.max(2000)))]

        /// Leaving out end tags changes nothing about the tree. (White space between them is left
        /// out here: in a table the parser joins it with the text after it, which then moves in
        /// front of the table together with it.)
        #[test]
        fn left_out_end_tags_would_have_done_nothing(
            pieces in prop::collection::vec(
                (
                    prop::sample::select(vec![
                        "a", "b", "i", "font", "nobr", "p", "div", "span", "h1", "h2", "ul", "li",
                        "dl", "dd", "dt", "table", "caption", "colgroup", "tbody", "tr", "td", "th",
                        "form", "button", "select", "option", "optgroup", "ruby", "rt", "object",
                        "marquee", "template", "svg", "math", "mi", "mtext", "foreignObject",
                        "desc", "title", "style", "textarea", "br", "img", "image", "body", "html",
                        "head", "x", "center", "pre", "address",
                    ]),
                    0_u8..5,
                ),
                0..40,
            )
        ) {
            let html: String = pieces
                .into_iter()
                .map(|(tag, kind)| match kind {
                    0 | 1 => format!("<{tag}>"),
                    2 | 3 => format!("</{tag}>"),
                    _ => "x".to_owned(),
                })
                .collect();
            let trees = [true, false].map(|skip_end_tags| {
                let mut work = MAX_WORK;
                let mut reached = LimitsReached::default();
                let nodes = build(&html, &Limits::default(), &mut reached, &mut work, skip_end_tags);
                let mut out = String::new();
                brackets(&nodes.unwrap(), DOCUMENT, &mut out);
                out
            });
            prop_assert_eq!(&trees[0], &trees[1], "{}", html);
        }
    }
}
