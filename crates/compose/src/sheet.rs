//! What a style sheet says about an element, for reading HTML whose look is not all in `style`
//! attributes: Outlook writes its paragraphs' margins and colours as classes.
//!
//! It reads the sheet the sanitiser wrote, so the rules are well formed and allow-listed already.
//! Understood are selectors made of names, classes and ids, one inside the other (`p.MsoNormal`,
//! `div .note`), outside `@media`; rules with anything else in them are left alone.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use cssparser::{Parser, Token};

use crate::markup::{Element, NodeId, Tree};
use crate::scope::blocks;
use crate::style::{Declarations, split_outside_strings};

/// What is read of a rule: the properties [`Declarations`] is asked for.
const PROPERTIES: &[&str] = &[
    "background",
    "background-color",
    "border",
    "border-bottom",
    "border-style",
    "border-top",
    "color",
    "display",
    "font-family",
    "font-size",
    "font-style",
    "font-weight",
    "height",
    "margin",
    "margin-bottom",
    "margin-left",
    "margin-right",
    "margin-top",
    "text-align",
    "text-decoration",
    "text-decoration-line",
    "vertical-align",
    "white-space",
    "width",
];

/// How many elements may be compared with selectors in one message. Afterwards only selectors for a
/// single name, class or id are looked at, whose cost follows the size of the message.
const MAX_WORK: u64 = 20_000_000;

/// The rules of a sheet.
#[derive(Debug, Default)]
pub(crate) struct Rules {
    all: Vec<Rule>,
    /// The rules by what their last part asks for: `#id`, `.class`, a name or `*`.
    by_key: HashMap<String, Vec<usize>>,
    work: Cell<u64>,
}

#[derive(Debug)]
struct Rule {
    /// What the element has to be.
    own: Compound,
    /// What it has to be in, the innermost first.
    around: Vec<Compound>,
    /// Ids, classes and names in the selector.
    weight: (usize, usize, usize),
    declarations: Vec<Declaration>,
}

/// A part of a selector without white space (`p.note`).
#[derive(Debug, Default)]
struct Compound {
    element: Option<String>,
    classes: Vec<String>,
    id: Option<String>,
}

/// `name: value`.
#[derive(Debug, Clone)]
struct Declaration {
    name: &'static str,
    value: String,
    is_important: bool,
    /// Its place in the sheet.
    order: usize,
}

impl Compound {
    fn matches(&self, element: &Element) -> bool {
        let classes = || {
            let classes = element.attr("class").unwrap_or_default();
            classes.split_ascii_whitespace()
        };
        self.element
            .as_ref()
            .is_none_or(|name| *name == element.name)
            && self
                .id
                .as_ref()
                .is_none_or(|id| element.attr("id") == Some(id))
            && self
                .classes
                .iter()
                .all(|class| classes().any(|own| own == class))
    }

    fn key(&self) -> String {
        match (&self.id, self.classes.last(), &self.element) {
            (Some(id), _, _) => format!("#{id}"),
            (None, Some(class), _) => format!(".{class}"),
            (None, None, Some(name)) => name.clone(),
            (None, None, None) => "*".to_owned(),
        }
    }
}

impl Rule {
    fn is_simple(&self) -> bool {
        self.around.is_empty() && self.own.classes.len() + usize::from(self.own.id.is_some()) <= 1
    }
}

impl Rules {
    /// Reads `css`, which the sanitiser wrote.
    pub(crate) fn parse(css: &str) -> Self {
        let mut rules = Self::default();
        // Selectors that say the same are one rule, so that an element has few.
        let mut known = HashMap::new();
        let mut order = 0;
        for (prelude, content) in blocks(css) {
            if prelude.starts_with('@') {
                continue;
            }
            let declarations = declarations(content, &mut order);
            if declarations.is_empty() {
                continue;
            }
            for selector in split_outside_strings(prelude, ',').map(str::trim) {
                let index = *known.entry(selector.to_owned()).or_insert_with(|| {
                    let rule = rule(selector)?;
                    rules
                        .by_key
                        .entry(rule.own.key())
                        .or_default()
                        .push(rules.all.len());
                    rules.all.push(rule);
                    Some(rules.all.len() - 1)
                });
                let Some(index) = index else { continue };
                let own = &mut rules.all[index].declarations;
                for declaration in &declarations {
                    let before = own.iter_mut().find(|own| own.name == declaration.name);
                    match before {
                        Some(before) if before.is_important && !declaration.is_important => {}
                        Some(before) => before.clone_from(declaration),
                        None => own.push(declaration.clone()),
                    }
                }
            }
        }
        rules
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Everything that is said about the element `id`, here and in its `style` attribute.
    /// `parents` is [`Tree::parents`].
    pub(crate) fn of<'a>(
        &'a self,
        id: NodeId,
        tree: &'a Tree,
        parents: &[NodeId],
    ) -> Declarations<'a> {
        let Some(element) = tree.element(id) else {
            return Declarations::default();
        };
        let own = Declarations::parse(element.attr("style").unwrap_or_default());
        if self.is_empty() {
            return own;
        }
        let mut found = self
            .rules_for(element)
            .filter(|rule| self.matches(rule, id, tree, parents))
            .flat_map(|rule| rule.declarations.iter().map(move |d| (rule.weight, d)))
            .collect::<Vec<_>>();
        found.sort_by_key(|(weight, declaration)| (*weight, declaration.order));
        let found = found
            .into_iter()
            .map(|(_, d)| (d.name, d.value.as_str(), d.is_important));
        own.over(found)
    }

    /// The rules whose last part asks for something `element` has.
    fn rules_for(&self, element: &Element) -> impl Iterator<Item = &Rule> {
        let classes = element.attr("class").unwrap_or_default();
        let classes = classes.split_ascii_whitespace().collect::<HashSet<_>>();
        ["*".to_owned(), element.name.clone()]
            .into_iter()
            .chain(classes.into_iter().map(|class| format!(".{class}")))
            .chain(element.attr("id").map(|id| format!("#{id}")))
            .filter_map(|key| self.by_key.get(&key))
            .flatten()
            .map(|index| &self.all[*index])
    }

    fn matches(&self, rule: &Rule, id: NodeId, tree: &Tree, parents: &[NodeId]) -> bool {
        let is = |compound: &Compound, id: NodeId| {
            let element = tree.element(id);
            // Looking through a long list of classes is more work.
            let classes = element
                .and_then(|e| e.attr("class"))
                .map_or(0, |c| c.len() / 16);
            let work = 1 + u64::try_from(classes).unwrap_or(u64::MAX);
            self.work.set(self.work.get().saturating_add(work));
            element.is_some_and(|element| compound.matches(element))
        };
        if !rule.is_simple() && self.work.get() > MAX_WORK {
            return false;
        }
        if !is(&rule.own, id) {
            return false;
        }
        // The nearest element that fits leaves the most for the rest.
        let mut place = id;
        rule.around.iter().all(|compound| {
            while let Some(parent) = parents.get(place).filter(|parent| **parent != place) {
                place = *parent;
                if is(compound, place) {
                    return true;
                }
            }
            false
        })
    }
}

/// The declarations of a rule that are read, with their places from `order` on.
fn declarations(content: &str, order: &mut usize) -> Vec<Declaration> {
    Declarations::parse(content)
        .iter()
        .filter_map(|(name, value, is_important)| {
            let name = PROPERTIES.iter().find(|known| **known == name)?;
            *order += 1;
            Some(Declaration {
                name,
                value: value.to_owned(),
                is_important,
                order: *order,
            })
        })
        .collect()
}

/// Reads a selector; `None` when it has something in it that is not understood.
fn rule(selector: &str) -> Option<Rule> {
    let mut compounds = vec![Compound::default()];
    let mut weight = (0, 0, 0);
    let mut input = Parser::new(selector);
    while let Ok(token) = input.next_including_whitespace().cloned() {
        let last = compounds.last_mut()?;
        match token {
            Token::WhiteSpace(_) => compounds.push(Compound::default()),
            Token::Delim('*') => {}
            Token::Ident(name) => {
                last.element = Some(name.to_string());
                weight.2 += 1;
            }
            Token::IDHash(id) if last.id.is_none() => {
                last.id = Some(id.to_string());
                weight.0 += 1;
            }
            Token::Delim('.') => {
                let class = input.expect_ident().ok()?.to_string();
                last.classes.push(class);
                weight.1 += 1;
            }
            _ => return None,
        }
    }
    let own = compounds.pop()?;
    compounds.reverse();
    Some(Rule {
        own,
        around: compounds,
        weight,
        declarations: Vec::new(),
    })
}

/// The longest style sheet Gmail reads: it drops an element that is longer, and those after it.
const MAX_SHEET_BYTES: usize = 8192;

/// `css` without what does nothing in `tree`, or harm: selectors that ask for classes, ids or
/// elements that are not there, and pictures (`url()`), for which Gmail drops a whole sheet.
pub(crate) fn needed(css: &str, tree: &Tree) -> String {
    let mut there = HashSet::new();
    for element in tree.elements() {
        there.insert(element.name.clone());
        let classes = element.attr("class").unwrap_or_default();
        there.extend(classes.split_ascii_whitespace().map(|c| format!(".{c}")));
        there.extend(element.attr("id").map(|id| format!("#{id}")));
    }
    let mut out = String::new();
    add_needed(css, &there, &mut out);
    out
}

fn add_needed(css: &str, there: &HashSet<String>, out: &mut String) {
    for (prelude, content) in blocks(css) {
        let (prelude, content) = if prelude.starts_with('@') {
            let mut inner = String::new();
            add_needed(content, there, &mut inner);
            (prelude.to_owned(), inner)
        } else {
            let selectors = split_outside_strings(prelude, ',')
                .map(str::trim)
                .filter(|selector| can_match(selector, there))
                .collect::<Vec<_>>();
            let declarations = split_outside_strings(content, ';')
                .filter(|declaration| !declaration.contains("url("))
                .collect::<Vec<_>>();
            (selectors.join(", "), declarations.join(";"))
        };
        if !prelude.is_empty() && !content.is_empty() {
            out.push_str(&prelude);
            out.push('{');
            out.push_str(&content);
            out.push('}');
        }
    }
}

/// Whether every name, class and id `selector` asks for is in `there`. What is in parentheses or
/// brackets is not looked at.
fn can_match(selector: &str, there: &HashSet<String>) -> bool {
    let mut input = Parser::new(selector);
    while let Ok(token) = input.next().cloned() {
        let wanted = match token {
            Token::Ident(name) => name.to_string(),
            Token::IDHash(id) => format!("#{id}"),
            Token::Delim('.') => match input.expect_ident() {
                Ok(class) => format!(".{class}"),
                Err(_) => return false,
            },
            Token::Colon => {
                // The name of a pseudo-class, or its parentheses.
                let _ = input.next();
                continue;
            }
            _ => continue,
        };
        if !there.contains(&wanted) {
            return false;
        }
    }
    true
}

/// `css` as `<style>` elements short enough for Gmail. The rules keep their order.
pub(crate) fn style_elements(css: &str) -> String {
    let mut out = String::new();
    let mut sheet = String::new();
    let mut finish = |sheet: &mut String| {
        if !sheet.is_empty() {
            out.push_str("<style>");
            out.push_str(sheet);
            out.push_str("</style>");
            sheet.clear();
        }
    };
    for (prelude, content) in blocks(css) {
        let rule = format!("{prelude}{{{content}}}");
        if sheet.len() + rule.len() > MAX_SHEET_BYTES {
            finish(&mut sheet);
        }
        sheet.push_str(&rule);
    }
    finish(&mut sheet);
    out
}

#[cfg(test)]
mod tests {
    use my_mail_sanitize::{Policy, sanitize};

    use super::*;

    /// The colour the element with the id `x` gets.
    fn colour(css: &str, html: &str) -> Option<String> {
        let safe = sanitize(&format!("<style>{css}</style>{html}"), &Policy::default());
        let tree = Tree::parse(safe.body());
        let rules = Rules::parse(safe.css());
        let parents = tree.parents();
        let is_x = |id: &NodeId| {
            let element = tree.element(*id);
            element.is_some_and(|element| element.attr("id") == Some("x"))
        };
        let id = (0..parents.len()).find(is_x).unwrap();
        let found = rules.of(id, &tree, &parents);
        found.get("color").map(str::to_owned)
    }

    #[test]
    fn the_strongest_rule_counts() {
        let html =
            "<div class='out o\u{308}'><div class=mid><p id=x class='a b 1'>x</p></div></div>";
        for (css, expected) in [
            ("p{color:red}", Some("red")),
            ("*{color:red}", Some("red")),
            ("p.a{color:red}p{color:blue}", Some("red")),
            (".a{color:red}.b{color:blue}", Some("blue")),
            (".b{color:red}.a{color:blue}", Some("blue")),
            (".b.a{color:red}.b{color:blue}", Some("red")),
            ("#x{color:red}p.a.b{color:blue}", Some("red")),
            (".\\31{color:red}", Some("red")),
            (".out p{color:red}p{color:blue}", Some("red")),
            (".out .mid p{color:red}", Some("red")),
            ("body .o\u{308} p{color:red}", Some("red")),
            (".mid .out p{color:red}", None),
            (".a .b{color:red}", None),
            ("div.a{color:red}", None),
            ("p{color:red !important}#x{color:blue}", Some("red")),
            ("p{color:red !important}p{color:blue}", Some("red")),
            ("p{color:red}p{color:blue !important}", Some("blue")),
            // Not understood.
            (".mid > p{color:red}", None),
            ("p:first-child{color:red}", None),
            ("p[class]{color:red}", None),
            ("@media (max-width:9px){p{color:red}}", None),
            ("", None),
        ] {
            assert_eq!(colour(css, html).as_deref(), expected, "{css}");
        }
    }

    #[test]
    fn a_style_attribute_is_stronger_unless_the_rule_is_important() {
        let html = "<p id=x style='color:green'>x</p>";
        assert_eq!(colour("#x{color:red}", html).as_deref(), Some("green"));
        assert_eq!(
            colour("p{color:red !important}", html).as_deref(),
            Some("red")
        );
        let html = "<p id=x style='color:green !important'>x</p>";
        assert_eq!(
            colour("p{color:red !important}", html).as_deref(),
            Some("green")
        );
    }

    #[test]
    fn only_what_does_something_stays() {
        let tree = Tree::parse("<p class='a b' id='i'><b>x</b></p>");
        for (css, kept) in [
            ("p{a:b}i{a:b}", "p{a:b}"),
            (".a, .c, p.b > b{a:b}", ".a, p.b > b{a:b}"),
            ("#i:not(.zz){a:b}#j{a:b}", "#i:not(.zz){a:b}"),
            (
                "b:nth-child(2n+1):hover{a:b}",
                "b:nth-child(2n+1):hover{a:b}",
            ),
            ("[title=\"q\"]{a:b}", "[title=\"q\"]{a:b}"),
            ("p{a:url(\"x;y\");c:d}b{a:url(\"x\")}", "p{c:d}"),
            ("@media x{i{a:b}}@media y{b{a:b}}", "@media y{b{a:b}}"),
        ] {
            assert_eq!(needed(css, &tree), kept, "{css}");
        }
    }
}
