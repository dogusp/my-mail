//! Style sheets: the message's `<style>` elements become one sheet with the rules that are kept,
//! alone or inside `@media`. Every other at-rule (`@import`, `@font-face`, `@keyframes`…) is left
//! out.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::mem;

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, Token,
};

use super::plain::Place;
use super::selector::{Selector, selectors};
use super::sight::{Rules, Said};
use super::tables::{MEDIA_FEATURES, MEDIA_WORDS, has};
use super::value::{Display, Size, declarations};
use super::write::{write_ident, write_number};
use super::{Context, count_remote, nested, refused};
use crate::dom::attribute;
use crate::found::Found;
use crate::names::BODY_ELEMENT;
use crate::policy::Policy;
use crate::urls::is_remote;
use html5ever::Attribute;

/// How deep `@media` rules may nest.
const MAX_MEDIA_NESTING: usize = 4;

/// The message's style sheets while they are collected.
#[derive(Debug, Default)]
pub(crate) struct StyleSheets {
    /// What is kept.
    pub(crate) css: String,
    /// How much was read, in bytes.
    read: usize,
    /// Whether something was left out because of its size.
    pub(crate) too_large: bool,
    /// How many sheets were read.
    pub(crate) count: usize,
    pub(crate) known: Known,
    /// The rules are written as a plain message has them.
    plain: bool,
    /// One of them is not on the list of a plain message.
    pub(crate) beyond_plain: bool,
}

/// What the rules say about sizes, as far as it can be told without working out which rules apply
/// to an element: those for one name, class or id, outside `@media`.
#[derive(Debug, Default)]
pub(crate) struct Known {
    sizes: HashMap<String, Size>,
    /// Whether a rule shows something (`display` other than `none`), so what is hidden may be a
    /// part of the message for another width.
    reveals: bool,
    /// What they say of what is seen, when that is wanted.
    pub(crate) sight: Option<Rules>,
}

impl Known {
    /// For what is seen of the message. `minds_screens` says whether rules that some screens follow count as such that may
    /// apply; otherwise they count for nothing.
    pub(crate) fn for_reading(minds_screens: bool) -> Self {
        Self {
            sight: Some(Rules::new(minds_screens)),
            ..Self::default()
        }
    }
}

impl StyleSheets {
    /// No sheets yet, with what an earlier look at all of them told.
    pub(crate) fn with(known: Known, plain: bool) -> Self {
        Self {
            known,
            plain,
            ..Self::default()
        }
    }

    /// The size that rules for its name, classes and id give an element.
    pub(crate) fn size_of(&self, element: &str, attrs: &[Attribute]) -> Size {
        let sizes = &self.known.sizes;
        let mut size = Size::default();
        if sizes.is_empty() {
            return size;
        }
        let mut apply = |selector: &str| {
            if let Some(stronger) = sizes.get(selector) {
                size = size.overridden_by(*stronger);
            }
        };
        apply("*");
        apply(element);
        let classes = attribute(attrs, "class").unwrap_or("");
        let classes = classes.split_ascii_whitespace().map(|class| ('.', class));
        let id = attribute(attrs, "id").map(|id| ('#', id));
        for (sign, name) in classes.chain(id) {
            let mut selector = format!("{element}{sign}");
            write_ident(name, &mut selector);
            apply(&selector[element.len()..]);
            apply(&selector);
        }
        size
    }

    /// Whether a rule shows something that is hidden otherwise.
    pub(crate) const fn reveals(&self) -> bool {
        self.known.reveals
    }

    /// Adds a `<style>` element's text; `media` is its attribute of that name.
    /// In the `last_rounds` a sheet that is not yet as it would be written is left out: it may never
    /// be.
    pub(crate) fn add(
        &mut self,
        css: &str,
        media: Option<&str>,
        last_rounds: bool,
        context: &mut Context<'_>,
    ) {
        let max = context.policy.limits.max_css_bytes;
        let css_read = &css[..css.floor_char_boundary(max - self.read.min(max))];
        self.too_large |= css_read.len() < css.len();
        self.read += css_read.len();
        self.count += 1;

        let condition = match media.map(str::trim) {
            None | Some("") => None,
            Some(media) => match media_query(&mut Parser::new(media)) {
                Some(condition) => Some(condition),
                None => return,
            },
        };
        let mut reader = Sheet {
            context,
            out: String::new(),
            room: max.saturating_sub(self.css.len()),
            too_large: false,
            known: &mut self.known,
            nesting: usize::from(condition.is_some()),
            applies: condition.as_deref().is_none_or(is_always),
            scoped: false,
            plain: self.plain,
            beyond_plain: false,
        };
        StyleSheetParser::new(&mut Parser::new(css_read), &mut reader).for_each(drop);
        self.too_large |= reader.too_large;
        self.beyond_plain |= reader.beyond_plain;
        let mut rules = reader.out;
        if let Some(condition) = condition
            && !rules.is_empty()
        {
            rules = format!("@media {condition}{{{rules}}}");
            if rules.len() > max.saturating_sub(self.css.len()) {
                self.too_large = true;
                return;
            }
        }
        if !last_rounds || rules == css {
            self.css.push_str(&rules);
        }
    }
}

/// The rules of a finished sheet for a page of ours: each matches only the message, whatever else
/// stands in the page. `:where` adds nothing to what a selector weighs, so the message's rules
/// stand to each other as they did.
pub(crate) fn scoped(css: &str, policy: &Policy) -> String {
    let mut reader = Sheet {
        context: &mut Context {
            policy,
            found: &mut Found::default(),
        },
        out: String::new(),
        room: usize::MAX,
        too_large: false,
        known: &mut Known::default(),
        nesting: 0,
        applies: true,
        scoped: true,
        plain: false,
        beyond_plain: false,
    };
    StyleSheetParser::new(&mut Parser::new(css), &mut reader).for_each(drop);
    reader.out
}

/// Reads a media query list (up to the end of `input`) and writes those queries anew that are
/// known. The others match nothing.
///
/// Queries for print are left out, and `screen` means `all`: a message is printed as it is shown.
/// Otherwise printing it could show, and so load, a picture for the first time and tell the sender.
fn media_query(input: &mut Parser<'_>) -> Option<String> {
    let queries = input.parse_comma_separated_ignoring_errors(|input| {
        let mut out = String::new();
        media_words(input, &mut out, 0)
            .filter(|()| !out.is_empty())
            .map(|()| out)
            .ok_or_else(refused)
    });
    (!queries.is_empty()).then(|| queries.join(", "))
}

fn media_words(input: &mut Parser<'_>, out: &mut String, nesting: usize) -> Option<()> {
    let space = |out: &mut String| {
        if !out.is_empty() && !out.ends_with('(') {
            out.push(' ');
        }
    };
    while let Ok(token) = input.next().cloned() {
        match token {
            Token::Ident(word) => {
                let mut word = word.to_ascii_lowercase();
                if word == "screen" {
                    "all".clone_into(&mut word);
                }
                if !has(MEDIA_WORDS, &word) {
                    return None;
                }
                space(out);
                out.push_str(&word);
            }
            Token::ParenthesisBlock if nesting < 2 => {
                space(out);
                out.push('(');
                nested(input, |input| {
                    if input
                        .try_parse(|input| media_feature(input, out).ok_or(()))
                        .is_ok()
                    {
                        return Some(());
                    }
                    media_words(input, out, nesting + 1)
                })?;
                out.push(')');
            }
            _ => return None,
        }
    }
    Some(())
}

/// `name` or `name: value`. Writes only when all of it is known.
fn media_feature(input: &mut Parser<'_>, out: &mut String) -> Option<()> {
    let mut written = input.expect_ident().ok()?.to_ascii_lowercase();
    if !has(MEDIA_FEATURES, &written) {
        return None;
    }
    if !input.is_exhausted() {
        input.expect_colon().ok()?;
        written.push_str(": ");
        match input.next().ok()?.clone() {
            Token::Number { value, .. } => write_number(f64::from(value), 4, &mut written),
            Token::Dimension { value, unit, .. }
                if matches!(
                    &*unit.to_ascii_lowercase(),
                    "px" | "em" | "rem" | "pt" | "cm" | "in" | "mm" | "dpi" | "dpcm" | "dppx"
                ) =>
            {
                write_number(f64::from(value), 4, &mut written);
                written.push_str(&unit.to_ascii_lowercase());
            }
            _ => return None,
        }
    }
    input.is_exhausted().then(|| out.push_str(&written))
}

/// Reads the rules of a sheet or of an `@media` block.
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
struct Sheet<'a, 'c> {
    context: &'a mut Context<'c>,
    out: String,
    /// How long `out` may become.
    room: usize,
    too_large: bool,
    known: &'a mut Known,
    /// How many `@media` the rules stand in.
    nesting: usize,
    /// Whether the rules count whatever the page is like.
    applies: bool,
    /// Whether the selectors match in the message only, see [`scoped`].
    scoped: bool,
    /// See [`StyleSheets`].
    plain: bool,
    beyond_plain: bool,
}

impl Sheet<'_, '_> {
    /// Adds a finished rule if there is room for it.
    fn rule(&mut self, rule: &str) {
        // Once one did not fit none does, so what is kept is the start of the sheet.
        if self.too_large || self.out.len() + rule.len() > self.room {
            self.too_large = true;
        } else {
            self.out.push_str(rule);
        }
    }
}

/// The at-rules that are looked into.
enum AtRule {
    Media(String),
    /// Left out; only its remote addresses are counted.
    Other,
}

impl<'i> AtRuleParser<'i> for Sheet<'_, '_> {
    type Prelude = AtRule;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<AtRule, ParseError<()>> {
        if name.eq_ignore_ascii_case("import") {
            let found = &mut self.context.found.remote;
            if let Ok(url) = input.expect_url_or_string() {
                found.other += usize::from(is_remote(&url));
            }
            return Err(refused());
        }
        if name.eq_ignore_ascii_case("media") && self.nesting < MAX_MEDIA_NESTING {
            let start = input.state();
            if let Some(condition) = media_query(input) {
                return Ok(AtRule::Media(condition));
            }
            input.reset(&start);
        }
        while input.next().is_ok() {}
        Ok(AtRule::Other)
    }

    fn parse_block(
        &mut self,
        rule: AtRule,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        let AtRule::Media(condition) = rule else {
            count_remote(input, self.context.found, 0);
            return Err(refused());
        };
        let around = condition.len() + "@media {}".len();
        let mut inner = Sheet {
            context: self.context,
            out: String::new(),
            room: self.room.saturating_sub(self.out.len() + around),
            too_large: self.too_large,
            known: self.known,
            nesting: self.nesting + 1,
            applies: self.applies && is_always(&condition),
            scoped: self.scoped,
            plain: self.plain,
            beyond_plain: false,
        };
        RuleBodyParser::new(input, &mut inner).for_each(drop);
        self.too_large |= inner.too_large;
        self.beyond_plain |= inner.beyond_plain;
        let rules = mem::take(&mut inner.out);
        if !rules.is_empty() {
            // Writing into a `String` cannot fail.
            let _ = write!(self.out, "@media {condition}{{{rules}}}");
        }
        Ok(())
    }
}

impl<'i> QualifiedRuleParser<'i> for Sheet<'_, '_> {
    type Prelude = Vec<Selector>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Vec<Selector>, ParseError<()>> {
        Ok(selectors(input))
    }

    fn parse_block(
        &mut self,
        selectors: Vec<Selector>,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<(), ParseError<()>> {
        if selectors.is_empty() {
            count_remote(input, self.context.found, 0);
            return Err(refused());
        }
        let interactive = selectors.iter().any(|selector| selector.interactive);
        let style = declarations(input, self.context.found, interactive);
        let size = style.size;
        self.known.reveals |= size.display.is_some_and(|display| display != Display::Gone);
        if self.nesting == 0 {
            for selector in selectors.iter().filter(|selector| selector.simple) {
                let known = self.known.sizes.entry(selector.css.clone()).or_default();
                *known = known.overridden_by(size);
            }
        }
        if let Some(rules) = &mut self.known.sight
            && (self.applies || rules.minds_screens)
        {
            let said = Said::of(&style);
            for selector in &selectors {
                match &selector.path {
                    Some(path) if self.applies => rules.add(path.clone(), &said),
                    _ => rules.add_doubtful(selector.last.clone(), &said),
                }
            }
        }
        let declarations = if self.plain {
            let place = Place {
                in_sheet: true,
                link: selectors.iter().all(|one| is_for_links(&one.css)),
                ..Place::default()
            };
            let Some(plain) = style.plain(place) else {
                self.beyond_plain = true;
                return Err(refused());
            };
            plain.css
        } else {
            style.write(self.context, size.is_pixel())
        };
        if !declarations.is_empty() {
            let mut list = Vec::with_capacity(selectors.len());
            for Selector { css, .. } in selectors {
                list.push(if self.scoped {
                    format!("{css}:where({BODY_ELEMENT}, {BODY_ELEMENT} *)")
                } else {
                    css
                });
            }
            self.rule(&format!("{}{{{declarations}}}", list.join(", ")));
        }
        Ok(())
    }
}

/// Whether a media query matches every page.
fn is_always(condition: &str) -> bool {
    condition == "all"
}

/// Whether a selector is one of those that Word gives the colours of links.
fn is_for_links(selector: &str) -> bool {
    matches!(
        selector,
        "a" | "a:link" | "a:visited" | "span.MsoHyperlink" | "span.MsoHyperlinkFollowed"
    )
}

impl DeclarationParser<'_> for Sheet<'_, '_> {
    type Declaration = ();
    type Error = ();
}

impl RuleBodyItemParser<'_, (), ()> for Sheet<'_, '_> {
    fn parse_declarations(&self) -> bool {
        false
    }

    fn parse_qualified(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(css: &str, media: Option<&str>, policy: &Policy) -> (StyleSheets, Found) {
        let mut found = Found::default();
        let mut sheets = StyleSheets::default();
        sheets.add(
            css,
            media,
            false,
            &mut Context {
                policy,
                found: &mut found,
            },
        );
        (sheets, found)
    }

    fn kept(css: &str) -> String {
        let policy = Policy::allowing_remote_pictures();
        let once = read(css, None, &policy).0.css;
        assert_eq!(read(&once, None, &policy).0.css, once, "{css}");
        assert!(!once.contains(['<', '&']), "{once}");
        once
    }

    #[test]
    fn rules_are_kept_and_at_rules_left_out() {
        for (css, expected) in [
            ("p{color:red}", "p{color:red}"),
            ("<!-- p { color : red ; } -->", "p{color:red}"),
            ("a,b{color:red}c{}", "a, b{color:red}"),
            (
                "@charset 'utf-8';@import 'x.css';p{color:red}",
                "p{color:red}",
            ),
            (
                "@font-face{font-family:x;src:url(x)}p{color:red}",
                "p{color:red}",
            ),
            (
                "@font-face{font-family:x}@keyframes a{from{color:red}}@supports (a:b){p{color:red}}",
                "",
            ),
            (
                "@page WordSection1{size:8.5in}div.WordSection1{page:WordSection1;color:red}",
                "div.WordSection1{color:red}",
            ),
            (
                "p{color:red;b{color:blue}}i{color:red}",
                "p{color:red}i{color:red}",
            ),
            ("p{color:red", "p{color:red}"),
            (
                "p{color:red}}i{color:blue}b{color:red}",
                "p{color:red}b{color:red}",
            ),
            ("::x{color:red}p{color:red}", "p{color:red}"),
            ("p{color:red</style><script>x", ""),
        ] {
            assert_eq!(kept(css), expected, "{css}");
        }
    }

    #[test]
    fn media_rules_ask_about_size_only() {
        for (query, expected) in [
            ("screen", "all"),
            (
                "only screen and (max-width:600px)",
                "only all and (max-width: 600px)",
            ),
            ("screen,(min-width : 1.50em)", "all, (min-width: 1.5em)"),
            // A message is printed as it is shown.
            ("print, screen", "all"),
            ("tv, not screen", "not all"),
            (
                "(-webkit-min-device-pixel-ratio:2)",
                "(-webkit-min-device-pixel-ratio: 2)",
            ),
            (
                "not ((width) or (device-height:1px))",
                "not ((width) or (device-height: 1px))",
            ),
        ] {
            assert_eq!(
                kept(&format!("@media {query}{{p{{color:red}}}}")),
                format!("@media {expected}{{p{{color:red}}}}")
            );
        }
        for query in [
            "(prefers-color-scheme:dark)",
            "(hover)",
            "(height:1px)",
            "(min-height:1px)",
            "(orientation:portrait)",
            "print",
            "not print",
            "print and (max-width:1px)",
            "tv",
            "screen and (max-width:600px) x",
            "(width>1px)",
            "(max-width:calc(1px))",
            "",
            "(max-width:1px 2px)",
            "(((width)))",
            "(max-width:x)",
            "(a,b)",
        ] {
            assert_eq!(
                kept(&format!("@media {query}{{p{{color:red}}}}i{{color:red}}")),
                "i{color:red}",
                "{query}"
            );
        }
        assert_eq!(
            kept("@media screen{@media all{p{color:red}}q{}}"),
            "@media all{@media all{p{color:red}}}"
        );
        assert_eq!(kept(&"@media screen{".repeat(10_000)), "");
        assert_eq!(
            kept(&format!("{}p{{color:red}}", "@media screen{".repeat(10))),
            ""
        );
    }

    #[test]
    fn the_media_attribute_wraps_the_sheet() {
        let policy = Policy::default();
        let css = |media| read("p{color:red}", media, &policy).0.css;
        assert_eq!(css(Some("")), "p{color:red}");
        assert_eq!(css(Some("print")), "");
        assert_eq!(css(Some("screen, print")), "@media all{p{color:red}}");
        assert_eq!(css(Some("(hover)")), "");
        assert_eq!(css(Some("screen{}")), "");
        assert_eq!(read("x", Some("screen"), &policy).0.css, "");
    }

    #[test]
    fn pictures_that_would_load_later_are_never_kept() {
        let url = "background:url(https://example.com/a.png)";
        for css in [
            format!("a:hover{{{url}}}"),
            format!("a, b:visited{{{url}}}"),
            format!("@media print{{p{{{url}}}}}"),
            format!("@media not print{{@media all{{p{{{url}}}}}}}"),
        ] {
            assert_eq!(kept(&css), "", "{css}");
            let found = read(&css, None, &Policy::allowing_remote_pictures()).1;
            assert_eq!((found.remote.pictures, found.remote.other), (0, 1), "{css}");
        }
        // Nor may what is there already show one.
        for css in [
            "p:hover b{display:block}",
            "p:not(:hover){display:none}",
            "a:focus{background:inherit}",
            "a:active{background-image:unset}",
            "@media print{p{display:block}}",
            "@media screen{p:hover{display:none}}",
        ] {
            assert_eq!(kept(css), "", "{css}");
        }
        assert_eq!(kept("a:hover{color:inherit}"), "a:hover{color:inherit}");
        assert_eq!(
            kept(&format!("p{{{url}}}")),
            "p{background:url(\"https://example.com/a.png\")}"
        );
    }

    #[test]
    fn a_picture_behind_a_pixel_is_one() {
        let css = "p{height:1px;background:url(https://example.com/a.png);width:1px}";
        let (sheets, found) = read(css, None, &Policy::allowing_remote_pictures());
        assert_eq!(
            sheets.css,
            "p{height:1px;background:none;width:1px;overflow:hidden}"
        );
        assert_eq!(
            (found.remote.pictures, found.remote.tracking_pixels),
            (0, 1)
        );
    }

    #[test]
    fn sizes_are_known_by_name_class_and_id() {
        use html5ever::{LocalName, QualName, ns};
        let attr = |name: &str, value: &str| Attribute {
            name: QualName::new(None, ns!(), LocalName::from(name)),
            value: value.into(),
        };
        let css = "img{width:9px}.a{width:1px}img.a{height:2px}#b{height:1px}.c .a{height:5px}\
                   @media all{.a{width:50px}}.\\31 {width:3px}";
        let sheets = read(css, None, &Policy::default()).0;
        let size = |element, attrs: &[Attribute]| {
            let size = sheets.size_of(element, attrs);
            (size.width, size.height)
        };
        assert_eq!(size("p", &[]), (None, None));
        assert_eq!(size("img", &[]), (Some(9.0), None));
        assert_eq!(size("p", &[attr("class", "x a")]), (Some(1.0), None));
        assert_eq!(size("img", &[attr("class", "a")]), (Some(1.0), Some(2.0)));
        assert_eq!(
            size("img", &[attr("id", "b"), attr("class", "a")]),
            (Some(1.0), Some(1.0))
        );
        assert_eq!(size("p", &[attr("class", "1")]), (Some(3.0), None));
        assert!(!sheets.reveals());
        assert!(
            !read("p{display:none}", None, &Policy::default())
                .0
                .reveals()
        );
        let css = "@media (width){p{display:block}}";
        assert!(read(css, None, &Policy::default()).0.reveals());
    }

    #[test]
    fn a_scoped_sheet_matches_in_the_message_only() {
        let css = "my-mail-body, a > b:hover{color:red}@media (width){*{color:red}}";
        assert_eq!(kept(css), css);
        assert_eq!(
            scoped(css, &Policy::default()),
            "my-mail-body:where(my-mail-body, my-mail-body *), \
             a > b:hover:where(my-mail-body, my-mail-body *){color:red}\
             @media (width){*:where(my-mail-body, my-mail-body *){color:red}}"
        );
    }

    #[test]
    fn the_last_rounds_keep_only_what_is_in_its_final_form() {
        let policy = Policy::default();
        for (css, stays) in [("p{color:red}", true), ("p { color: red }", false)] {
            let mut sheets = StyleSheets::default();
            let mut found = Found::default();
            let mut context = Context {
                policy: &policy,
                found: &mut found,
            };
            sheets.add(css, None, true, &mut context);
            assert_eq!(!sheets.css.is_empty(), stays, "{css}");
        }
    }

    #[test]
    fn remote_addresses_in_what_is_left_out_are_counted() {
        for css in [
            "@import url(https://example.com/a.css);",
            "@import 'https://example.com/a.css' screen;",
            "@font-face{src:url(https://example.com/a.woff2) format('woff2')}",
            "a::before{content:url(https://example.com/a.png)}",
            "@supports (a:b){p{background:url(https://example.com/a.png)}}",
        ] {
            assert_eq!(
                read(css, None, &Policy::default()).1.remote.other,
                1,
                "{css}"
            );
        }
    }

    #[test]
    fn large_sheets_are_cut_between_rules() {
        let mut policy = Policy::default();
        policy.limits.max_css_bytes = 40;
        let mut found = Found::default();
        let mut sheets = StyleSheets::default();
        let mut context = Context {
            policy: &policy,
            found: &mut found,
        };
        sheets.add("p{color:red}", None, false, &mut context);
        assert!(!sheets.too_large);
        sheets.add(
            "q{color:red}i{color:red}b{color:red}",
            None,
            false,
            &mut context,
        );
        assert!(sheets.too_large);
        assert_eq!(sheets.css, "p{color:red}q{color:red}i{color:red}");
        sheets.add("u{color:red}", None, false, &mut context);
        assert_eq!(sheets.css.len(), 36);

        // What is written can be longer than what was read.
        let mut sheets = StyleSheets::default();
        sheets.add(
            "p{margin:0}q{margin:0,0,0,0,0,0,0}i{top:1}",
            None,
            false,
            &mut context,
        );
        assert!(sheets.css.len() <= 40, "{}", sheets.css);
        let mut sheets = StyleSheets::default();
        sheets.add(
            "p{color:red}q{color:red}",
            Some("screen and (width)"),
            false,
            &mut context,
        );
        assert!(sheets.too_large);
        assert_eq!(sheets.css, "");
    }
}
