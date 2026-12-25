//! Selectors: written anew from the kinds that are known. The message's `<body>` is the element
//! [`BODY_ELEMENT`] in the result, so `body` becomes that name, which weighs the same in the
//! cascade; `html`, which has no counterpart, means the body too when it stands alone.

use cssparser::{Parser, Token, parse_nth};

use super::nested;
use super::sight;
use super::tables::{INTERACTIVE, NTH_FUNCTIONS, PSEUDO_CLASSES, has};
use super::write::{write_ident, write_string};
use crate::names::{BODY_ELEMENT, is_reserved};

/// A selector that is kept.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Selector {
    pub(super) css: String,
    /// Whether it depends on what the reader does (`:hover`).
    pub(super) interactive: bool,
    /// Whether it is about one element alone, by its name, classes and ids.
    pub(super) simple: bool,
    /// The same as names, classes and ids; `None` when there is more to it.
    pub(super) path: Option<sight::Path>,
    /// The names, classes and ids of the element it is about: it matches no other elements, though perhaps not all of these.
    pub(super) last: sight::Compound,
}

/// Reads a list of selectors and returns those that are kept. (A browser would drop the whole rule
/// over one it does not know; mail relies on the others being applied by some programs.)
pub(super) fn selectors(input: &mut Parser<'_>) -> Vec<Selector> {
    input.parse_comma_separated_ignoring_errors(|input| selector(input).ok_or_else(super::refused))
}

/// Simple selectors that apply to one element.
#[derive(Default)]
struct Compound {
    /// `html` or `:root`.
    root: bool,
    /// `body`.
    body: bool,
    /// A type, or `*`.
    element: Option<String>,
    /// The classes, ids and so on, written.
    rest: String,
    /// The classes and ids as they are.
    names: sight::Compound,
    /// There is more in it than names, classes and ids.
    more: bool,
}

impl Compound {
    fn is_empty(&self) -> bool {
        !self.root && !self.body && self.element.is_none() && self.rest.is_empty()
    }

    /// The names, classes and ids in it.
    fn asks_for(&self) -> sight::Compound {
        let element = if self.body || self.root {
            Some(BODY_ELEMENT.to_owned())
        } else {
            self.element.clone().filter(|name| name != "*")
        };
        sight::Compound {
            element,
            ..self.names.clone()
        }
    }

    fn write(&self, out: &mut String) {
        if self.body {
            out.push_str(BODY_ELEMENT);
        } else if let Some(element) = &self.element {
            if element == "*" {
                out.push('*');
            } else {
                write_ident(element, out);
            }
        }
        out.push_str(&self.rest);
    }
}

fn selector(input: &mut Parser<'_>) -> Option<Selector> {
    let mut interactive = false;
    // Each compound with the combinator in front of it.
    let mut compounds: Vec<(char, Compound)> = Vec::new();
    let mut combinator = ' ';
    let mut spaced = false;
    let mut current = Compound::default();
    while let Ok(token) = input.next_including_whitespace().cloned() {
        match token {
            Token::WhiteSpace(_) => spaced = true,
            Token::Delim(sign @ ('>' | '+' | '~')) => {
                if current.is_empty() {
                    return None;
                }
                compounds.push((combinator, std::mem::take(&mut current)));
                combinator = sign;
                spaced = false;
            }
            token => {
                if spaced && !current.is_empty() {
                    compounds.push((combinator, std::mem::take(&mut current)));
                    combinator = ' ';
                }
                spaced = false;
                simple(&token, input, &mut current, &mut interactive, true)?;
            }
        }
    }
    if current.is_empty() {
        return None;
    }
    compounds.push((combinator, current));
    let path = path(&compounds);
    let last = compounds.last().map(|(_, last)| last.asks_for())?;
    let simple = compounds.len() == 1;
    write(compounds).map(|css| Selector {
        simple: simple && !css.contains([':', '[']),
        css,
        interactive,
        path,
        last,
    })
}

fn path(compounds: &[(char, Compound)]) -> Option<sight::Path> {
    compounds
        .iter()
        // `html .x` is `.x`.
        .skip(usize::from(compounds.len() > 1 && compounds[0].1.root))
        .map(|(combinator, one)| {
            let directly = match combinator {
                ' ' => false,
                '>' => true,
                _ => return None,
            };
            (!one.more).then(|| (directly, one.asks_for()))
        })
        .collect()
}

/// Writes the compounds, with `html` and `body` in their places.
fn write(mut compounds: Vec<(char, Compound)>) -> Option<String> {
    let alone = compounds.len() == 1;
    let (_, first) = compounds.first_mut()?;
    if first.root {
        if first.body || first.element.is_some() || !first.rest.is_empty() {
            return None;
        }
        if alone {
            first.body = true;
        } else {
            // `html .x` is `.x`; the only child of `html` is `body`.
            let (combinator, next) = &compounds[1];
            if !(*combinator == ' ' || (*combinator == '>' && next.body)) {
                return None;
            }
            compounds.remove(0);
        }
    }
    let mut out = String::new();
    for (index, (combinator, compound)) in compounds.iter().enumerate() {
        let misplaced_body = compound.body && (index > 0 || compound.element.is_some());
        if misplaced_body || (compound.root && !compound.body) {
            return None;
        }
        if index > 0 {
            if *combinator != ' ' {
                out.push(' ');
                out.push(*combinator);
            }
            out.push(' ');
        }
        compound.write(&mut out);
    }
    Some(out)
}

/// Adds the simple selector that starts with `token`; `None` if it is not known.
fn simple(
    token: &Token<'_>,
    input: &mut Parser<'_>,
    compound: &mut Compound,
    interactive: &mut bool,
    negation: bool,
) -> Option<()> {
    match token {
        Token::Ident(name) if compound.is_empty() => {
            let name = name.to_ascii_lowercase();
            match &*name {
                "html" => compound.root = true,
                "body" | BODY_ELEMENT => compound.body = true,
                _ => compound.element = Some(name),
            }
        }
        Token::Delim('*') if compound.is_empty() => compound.element = Some("*".to_owned()),
        Token::IDHash(id) if !is_reserved(id) => {
            compound.names.ids.push(id.to_string());
            compound.rest.push('#');
            write_ident(id, &mut compound.rest);
        }
        Token::Delim('.') => {
            let Ok(Token::Ident(class)) = input.next_including_whitespace() else {
                return None;
            };
            if is_reserved(class) {
                return None;
            }
            compound.names.classes.push(class.to_string());
            compound.rest.push('.');
            write_ident(class, &mut compound.rest);
        }
        Token::SquareBracketBlock => {
            compound.more = true;
            let written = nested(input, attribute)?;
            compound.rest.push_str(&written);
        }
        Token::Colon => {
            pseudo_class(input, compound, interactive, negation)?;
            compound.more |= !compound.root;
        }
        _ => return None,
    }
    Some(())
}

fn pseudo_class(
    input: &mut Parser<'_>,
    compound: &mut Compound,
    interactive: &mut bool,
    negation: bool,
) -> Option<()> {
    match input.next_including_whitespace().ok()?.clone() {
        Token::Ident(name) => {
            let name = name.to_ascii_lowercase();
            if name == "root" && compound.is_empty() {
                compound.root = true;
                return Some(());
            }
            if !has(PSEUDO_CLASSES, &name) {
                return None;
            }
            *interactive |= has(INTERACTIVE, &name);
            compound.rest.push(':');
            compound.rest.push_str(&name);
        }
        Token::Function(name) => {
            let name = name.to_ascii_lowercase();
            let written = if has(NTH_FUNCTIONS, &name) {
                let (step, offset) = nested(input, |input| parse_nth(input).ok())?;
                format!("{step}n{offset:+}")
            } else if name == "not" && negation {
                nested(input, |input| {
                    let mut inner = Compound::default();
                    while let Ok(token) = input.next_including_whitespace().cloned() {
                        if !matches!(token, Token::WhiteSpace(_)) {
                            simple(&token, input, &mut inner, interactive, false)?;
                        }
                    }
                    let mut out = String::new();
                    inner.write(&mut out);
                    (!inner.root && !out.is_empty()).then_some(out)
                })?
            } else {
                return None;
            };
            compound.rest.push(':');
            compound.rest.push_str(&name);
            compound.rest.push('(');
            compound.rest.push_str(&written);
            compound.rest.push(')');
        }
        _ => return None,
    }
    Some(())
}

/// Reads the inside of `[name="value" i]`.
fn attribute(input: &mut Parser<'_>) -> Option<String> {
    let mut out = String::from("[");
    write_ident(&input.expect_ident().ok()?.to_ascii_lowercase(), &mut out);
    if !input.is_exhausted() {
        out.push_str(match input.next().ok()? {
            Token::Delim('=') => "=",
            Token::IncludeMatch => "~=",
            Token::DashMatch => "|=",
            Token::PrefixMatch => "^=",
            Token::SuffixMatch => "$=",
            Token::SubstringMatch => "*=",
            _ => return None,
        });
        write_string(input.expect_ident_or_string().ok()?, &mut out);
        if !input.is_exhausted() {
            input.expect_ident_matching("i").ok()?;
            out.push_str(" i");
        }
    }
    out.push(']');
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(css: &str) -> Vec<Selector> {
        selectors(&mut Parser::new(css))
    }

    fn written(css: &str) -> String {
        let join = |selectors: Vec<Selector>| {
            selectors
                .into_iter()
                .map(|s| s.css)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let once = join(read(css));
        assert_eq!(join(read(&once)), once, "{css}");
        once
    }

    #[test]
    fn known_selectors_are_kept() {
        for (css, kept) in [
            ("P", "p"),
            ("*", "*"),
            ("p.MsoNormal , li.MsoNormal", "p.MsoNormal, li.MsoNormal"),
            ("#Footer  td>a", "#Footer td > a"),
            ("a + b~c", "a + b ~ c"),
            (".a.b#c", ".a.b#c"),
            ("a:link, a:HOVER", "a:link, a:hover"),
            ("tr:nth-child(odd)", "tr:nth-child(2n+1)"),
            ("tr:nth-child( -n + 3 )", "tr:nth-child(-1n+3)"),
            ("td:not(.x):not( [a] )", "td:not(.x):not([a])"),
            ("a[HREF^='tel:' i][x-y]", "a[href^=\"tel:\" i][x-y]"),
            ("a[class~=x]", "a[class~=\"x\"]"),
            ("a[class='</style>']", "a[class=\"\\3c /style\\3e \"]"),
            ("o\\:p", "o\\3a p"),
            (".\\31 0", ".\\31 0"),
        ] {
            assert_eq!(written(css), kept, "{css}");
        }
    }

    #[test]
    fn the_body_has_a_stand_in() {
        for (css, kept) in [
            ("body", "my-mail-body"),
            ("html", "my-mail-body"),
            (":root", "my-mail-body"),
            ("html, body", "my-mail-body, my-mail-body"),
            ("html body.x > p", "my-mail-body.x > p"),
            ("html > body", "my-mail-body"),
            ("html .x", ".x"),
            (":root p", "p"),
            ("body[style*='x']", "my-mail-body[style*=\"x\"]"),
            ("my-mail-body p", "my-mail-body p"),
            // These match nothing in a message.
            ("html > p", ""),
            ("html + p", ""),
            ("html.x p", ""),
            ("div body", ""),
            ("u + .y body", ""),
            ("p html", ""),
            ("html html p", ""),
        ] {
            assert_eq!(written(css), kept, "{css}");
        }
    }

    #[test]
    fn one_unknown_selector_leaves_the_others() {
        assert_eq!(written("a::before, p, b:has(c), .x:is(y), i"), "p, i");
        for css in [
            "",
            ",",
            ">",
            "> a",
            "a >",
            "a > > b",
            "a::after",
            "a:unknown",
            "a:not()",
            "a:not(b c)",
            "a:not(:not(b))",
            "a:not(:root)",
            "&",
            "a|b",
            "v\\:*",
            "a[b",
            "a[]",
            "a[b=]",
            "a[b=c d]",
            "a[b!=c]",
            "a[b=1]",
            "a..b",
            "a. b",
            "a#1",
            ":",
            "a:nth-child(x)",
            "a:lang(en)",
            "a/**/b",
            ".my-mail-x",
            "#MY-MAIL-body",
            "a{",
            "1a",
            "'a'",
            ":host",
            ":scope",
        ] {
            let kept = written(css);
            assert!(kept.is_empty() || kept == "a[b]", "{css}: {kept}");
        }
    }

    #[test]
    fn selectors_that_follow_the_reader_are_marked() {
        assert!(read("a:hover")[0].interactive);
        assert!(read("a:not(:visited) b")[0].interactive);
        assert!(!read("a:link")[0].interactive);
    }
}
