//! An independent check of sanitised messages, for the tests and the fuzz targets. It shares no
//! code and no table with the sanitiser: it reads the result with html5ever's tokenizer and
//! cssparser and panics on anything that does not belong in a safe message.

// Each test binary uses its part of this module, and a check that fails is a failing test.
#![allow(dead_code, clippy::panic, clippy::unwrap_used)]

use std::cell::RefCell;

use cssparser::{Parser, Token as Css};
use html5ever::buffer_queue::BufferQueue;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};
use my_mail_sanitize::{Policy, RemoteContent, Sanitized, sanitize};

const ELEMENTS: &str = " a abbr acronym address article aside b bdi big blockquote br caption center \
    cite code col colgroup dd del dfn dir div dl dt em figcaption figure font footer h1 h2 h3 h4 \
    h5 h6 header hgroup hr i img ins kbd li main mark menu nav ol p pre q rp rt ruby s samp \
    section small span strike strong sub sup table tbody td tfoot th thead time tr tt u ul var \
    wbr my-mail-body ";

const PLAIN_ATTRIBUTES: &str = " align alt aria-hidden bgcolor border bordercolor cellpadding \
    cellspacing clear color colspan datetime dir face frame headers height hidden hspace lang \
    noshade nowrap rel reversed role rowspan rules scope size span start title type valign value \
    vspace width ";

const FUNCTIONS: &str = " url rgb rgba hsl hsla hwb lab lch oklab oklch color color-mix calc min \
    max clamp -webkit-calc linear-gradient radial-gradient conic-gradient \
    repeating-linear-gradient repeating-radial-gradient repeating-conic-gradient \
    -webkit-linear-gradient -webkit-radial-gradient -webkit-repeating-linear-gradient \
    -webkit-repeating-radial-gradient not nth-child nth-last-child nth-of-type nth-last-of-type ";

const PROPERTIES_NEVER: &str = " position top right bottom left inset z-index transform translate \
    rotate scale filter backdrop-filter clip-path mask mask-image content cursor behavior \
    -moz-binding animation transition zoom pointer-events unicode-bidi border-image \
    background-attachment src offset-path anchor-name writing-mode ";

fn listed(list: &str, word: &str) -> bool {
    !word.is_empty() && !word.contains(' ') && list.contains(&format!(" {word} "))
}

/// Sanitises `html` under both policies and checks everything that must hold for any input.
pub(crate) fn check(html: &str) {
    for policy in [Policy::default(), Policy::allowing_remote_pictures()] {
        check_with(html, &policy);
    }
}

/// Sanitises `html`, checks the result and that sanitising it again changes nothing.
pub(crate) fn check_with(html: &str, policy: &Policy) -> Sanitized {
    let result = check_any(html, policy);
    // No markup is known that does not settle; one that shows up here is worth a look.
    assert!(!result.report().limits.markup, "did not settle: {html:?}");
    result
}

/// The same for a message that may be shown as text.
pub(crate) fn check_any(html: &str, policy: &Policy) -> Sanitized {
    let result = sanitize(html, policy);
    is_safe(&result, policy.remote_content);
    let again = sanitize(&result.html(), policy);
    assert_eq!(again.body(), result.body(), "not stable: {html:?}");
    assert_eq!(again.css(), result.css(), "not stable: {html:?}");
    assert_eq!(again.report().links, result.report().links);
    assert_eq!(again.report().inline_parts, result.report().inline_parts);
    if policy.remote_content == RemoteContent::Block {
        assert!(!again.report().remote.any(), "{html:?}");
    } else {
        assert_eq!(
            again.report().remote.pictures,
            result.report().remote.pictures
        );
        assert_eq!(again.report().remote.tracking_pixels, 0);
        assert_eq!(again.report().remote.other, 0);
    }
    assert!(!again.report().limits.text_is_missing() || result.report().limits.text_is_missing());
    result
}

fn is_safe(result: &Sanitized, remote: RemoteContent) {
    assert!(!result.css().contains("print") || !result.css().contains("@media print"));
    let body = result.body();
    assert!(body.starts_with("<my-mail-body") && body.ends_with("</my-mail-body>"));
    assert!(!result.css().contains(['<', '&']), "{}", result.css());
    let checker = Checker {
        remote,
        open: RefCell::new(Vec::new()),
        links: RefCell::new(Vec::new()),
    };
    let tokenizer = Tokenizer::new(checker, TokenizerOpts::default());
    let input = BufferQueue::default();
    input.push_back(result.html().into());
    let _ = tokenizer.feed(&input);
    assert!(input.is_empty());
    tokenizer.end();
    assert!(
        tokenizer.sink.open.borrow().is_empty(),
        "unbalanced: {body}"
    );
    let reported: Vec<_> = result.report().links.iter().map(|l| &l.target).collect();
    assert_eq!(
        tokenizer.sink.links.borrow().iter().collect::<Vec<_>>(),
        reported
    );
    for link in &result.report().links {
        assert!(link.target.is_ascii());
        assert!(
            !link
                .text
                .chars()
                .any(|c| c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c))
        );
    }
}

struct Checker {
    remote: RemoteContent,
    open: RefCell<Vec<String>>,
    /// The targets, in order.
    links: RefCell<Vec<String>>,
}

impl TokenSink for Checker {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) if tag.kind == StartTag => return self.start(&tag),
            Token::TagToken(tag) => {
                assert_eq!(self.open.borrow_mut().pop().as_deref(), Some(&*tag.name));
                assert_eq!(tag.attrs.len(), 0, "attributes on an end tag");
            }
            Token::CharacterTokens(text) => {
                if self
                    .open
                    .borrow()
                    .last()
                    .is_some_and(|name| name == "style")
                {
                    self.css(&text, true);
                } else {
                    assert!(!self.open.borrow().is_empty(), "text outside: {text:?}");
                    assert!(
                        !text.contains(['\u{202d}', '\u{202e}', '\r', '\u{7f}', '\u{1b}']),
                        "{text:?}"
                    );
                }
            }
            Token::ParseError(error) => panic!("parse error: {error}"),
            Token::EOFToken => {}
            Token::DoctypeToken(_) | Token::CommentToken(_) | Token::NullCharacterToken => {
                panic!("neither comments nor document types nor NUL: {token:?}")
            }
        }
        TokenSinkResult::Continue
    }
}

impl Checker {
    fn start(&self, tag: &Tag) -> TokenSinkResult<()> {
        let name = &*tag.name;
        let depth = self.open.borrow().len();
        if !matches!(name, "br" | "col" | "hr" | "img" | "wbr") {
            self.open.borrow_mut().push(name.to_owned());
        }
        assert!(!tag.self_closing && !tag.had_duplicate_attributes);
        if name == "style" {
            assert!(depth == 0 && tag.attrs.is_empty());
            return TokenSinkResult::RawData(RawKind::Rawtext);
        }
        assert!(listed(ELEMENTS, name), "element {name}");
        assert_eq!(
            depth == 0,
            name == "my-mail-body",
            "{name} at depth {depth}"
        );
        for attr in &tag.attrs {
            self.attribute(name, &attr.name.local, &attr.value);
        }
        TokenSinkResult::Continue
    }

    fn attribute(&self, element: &str, name: &str, value: &str) {
        assert!(
            !value.contains(|c: char| c.is_control()),
            "{name}={value:?}"
        );
        match name {
            "href" => {
                assert_eq!(element, "a");
                if !value.starts_with('#') {
                    assert!(
                        ["https://", "http://", "mailto:"]
                            .iter()
                            .any(|s| value.starts_with(s)),
                        "link {value}"
                    );
                    self.links.borrow_mut().push(value.to_owned());
                }
                assert!(!value.to_ascii_lowercase().starts_with("#my-mail-"));
            }
            "src" => {
                assert_eq!(element, "img");
                self.picture(value);
            }
            "background" => self.picture(value),
            "hidden" => assert_eq!(value, ""),
            "style" => self.css(value, false),
            "class" | "id" | "name" => assert!(
                !value
                    .split_whitespace()
                    .any(|v| v.to_ascii_lowercase().starts_with("my-mail-")),
                "{name}={value}"
            ),
            _ => assert!(listed(PLAIN_ATTRIBUTES, name), "attribute {name}"),
        }
    }

    fn picture(&self, url: &str) {
        let allowed = url.starts_with("my-mail-cid:")
            || ["png", "jpeg", "gif", "webp"]
                .iter()
                .any(|kind| url.starts_with(&format!("data:image/{kind};base64,")))
            || (self.remote == RemoteContent::Allow && url.starts_with("https://"));
        assert!(allowed, "picture {url}");
    }

    fn css(&self, css: &str, sheet: bool) {
        self.tokens(&mut Parser::new(css), !sheet);
    }

    /// Walks over the tokens; in a declaration list every name in front of a colon is a property.
    fn tokens(&self, input: &mut Parser<'_>, declarations: bool) {
        let mut property: Option<String> = None;
        while let Ok(token) = input.next().cloned() {
            let previous = property.take();
            match token {
                Css::Ident(name) => property = Some(name.to_ascii_lowercase()),
                Css::Colon if declarations => {
                    if let Some(name) = previous {
                        assert!(!listed(PROPERTIES_NEVER, &name), "property {name}");
                        assert!(!name.starts_with("--"), "property {name}");
                        if name == "overflow" {
                            let value = input.next().cloned();
                            assert!(!matches!(&value, Ok(Css::Ident(v)) if &**v == "visible"));
                        }
                    }
                }
                Css::AtKeyword(name) => assert_eq!(&*name, "media"),
                Css::Function(name) => {
                    assert!(listed(FUNCTIONS, &name), "function {name}");
                    let is_url = &*name == "url";
                    self.nested(input, |checker, input| {
                        if is_url {
                            checker.picture(input.expect_string().unwrap());
                            assert!(input.is_exhausted());
                        } else {
                            checker.tokens(input, false);
                        }
                    });
                }
                Css::CurlyBracketBlock => {
                    // Rules in an `@media` block look like declarations with odd names at worst.
                    self.nested(input, |checker, input| checker.tokens(input, true));
                }
                Css::ParenthesisBlock | Css::SquareBracketBlock => {
                    self.nested(input, |checker, input| checker.tokens(input, false));
                }
                Css::UnquotedUrl(_) | Css::BadUrl(_) | Css::BadString(_) | Css::CDO | Css::CDC => {
                    panic!("token {token:?}")
                }
                Css::CloseParenthesis | Css::CloseSquareBracket | Css::CloseCurlyBracket => {
                    panic!("unbalanced")
                }
                _ => {}
            }
        }
    }

    fn nested(&self, input: &mut Parser<'_>, walk: impl FnOnce(&Self, &mut Parser<'_>)) {
        input
            .parse_nested_block(|input| {
                walk(self, input);
                Ok::<(), cssparser::ParseError<()>>(())
            })
            .unwrap();
    }
}
