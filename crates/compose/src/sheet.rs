//! What a style sheet says about an element, for reading HTML whose look is not all in `style`
//! attributes: Outlook writes its paragraphs' margins and colours as classes, and what is hidden must not
//! be read, or sent under the user's name.
//!
//! It reads the sheet the sanitiser wrote, so the rules are well formed and allow-listed already. Every
//! selector it lets through is understood ([`Selector`]), and `@media` as far as it does not depend on how large the
//! screen is ([`Screen`]). What may hide something and cannot be told hides it, and the reader is told
//! that something may be missing.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::markup::{Node, NodeId, ROOT, Tree};
use crate::media::{self, Screen};
use crate::scope::blocks;
use crate::selector::{Compound, Part, Places, Selector, Weight, can_match};
use crate::sight::Sight;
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
    "visibility",
    "white-space",
    "width",
];

/// How much may be done to find out what a sheet says about the elements of one message, in steps: a rule looked at, an element a
/// selector is compared with, a declaration given to a selector or taken.
///
/// Decided on 2026-12-24. Rules times elements has no other limit: a message of 2.4 MB made to be slow took 26 seconds. A thread
/// written by Outlook needs 4 steps for an element, so a tenth of this for the most elements the sanitiser keeps, and messages
/// made to be slow reach it in under half a second.
///
/// What a rule would have said about an element is not known afterwards. Then nothing of the sheet counts for it, except that it is
/// hidden if any rule could hide it: the reader may miss something, which is said (`is_cut`), but nothing that was hidden is
/// shown, or sent.
const MAX_WORK: u64 = 5_000_000;

/// The rules of a sheet.
#[derive(Debug, Default)]
pub(crate) struct Rules {
    all: Vec<Rule>,
    /// The rules by what their last part asks for.
    by_part: HashMap<Part<'static>, Vec<usize>>,
    /// What the last parts of the rules ask for that hide something.
    hiding: HashSet<Part<'static>>,
    places: Places,
    work: Cell<u64>,
    /// Something was left out that may be seen on some screens.
    left_out: Cell<bool>,
    /// What is there and not seen.
    sight: Sight,
}

#[derive(Debug)]
struct Rule {
    selector: Selector,
    weight: Weight,
    /// Whether it counts for what it matches. It may not where the size of the screen decides, or its selector is not understood.
    is_sure: bool,
    /// The last block whose declarations it has.
    block: usize,
    declarations: Vec<Declaration>,
}

/// `name: value`.
#[derive(Debug, Clone)]
struct Declaration {
    name: &'static str,
    /// Shared by the selectors in front of the block, which can be very many.
    value: Rc<str>,
    is_important: bool,
    /// Its place in the sheet.
    order: usize,
}

/// Whether a value hides an element.
type Hides = fn(&str) -> bool;

/// The two properties that hide an element, each with whether a value does. In mail nothing else is asked for so often, and
/// for the others (text of no size, in the colour behind it) one would have to lay the message out.
const HIDING: [(&str, Hides); 2] = [
    ("display", |value| value == "none"),
    ("visibility", |value| matches!(value, "hidden" | "collapse")),
];

impl Declaration {
    fn hides(&self) -> bool {
        HIDING
            .iter()
            .any(|(name, hides)| self.name == *name && hides(&self.value))
    }
}

/// A declaration of a rule that matches an element.
struct Found<'a> {
    rule: &'a Rule,
    declaration: &'a Declaration,
}

/// How strong a declaration is: whether it is important, whether it is in the element's own `style`, then as in the sheet.
type Strength = (bool, bool, Weight, usize);

impl Found<'_> {
    fn strength(&self) -> Strength {
        let Declaration {
            is_important,
            order,
            ..
        } = self.declaration;
        (*is_important, false, self.rule.weight, *order)
    }
}

/// Whether an element is hidden in one of the ways of [`HIDING`].
#[derive(Clone, Copy)]
struct Hidden {
    /// As far as is known.
    is_so: bool,
    /// A rule that may count says otherwise.
    is_unsure: bool,
}

impl Rules {
    /// Reads `css`, which the sanitiser wrote, for the elements of `tree` on such a `screen`: rules for others cost nothing.
    pub(crate) fn parse(css: &str, tree: &Tree, screen: &Screen) -> Self {
        Self::among(css, tree, &Part::all_of(tree), screen)
    }

    /// The same for what is in `nodes` and around them alone: rules for the rest of `tree` cost nothing either.
    pub(crate) fn parse_for(css: &str, tree: &Tree, nodes: &[NodeId], screen: &Screen) -> Self {
        if css.is_empty() {
            return Self::default();
        }
        let mut there = HashSet::new();
        let mut inside = nodes.to_vec();
        while let Some(id) = inside.pop() {
            if let Some(element) = tree.element(id) {
                there.extend(Part::of(element));
                inside.extend(&element.children);
            }
        }
        // What the nodes stand in, and beside.
        let parents = tree.parents();
        let mut around = HashSet::new();
        for node in nodes {
            let mut id = *node;
            while id != ROOT && around.insert(parents[id]) {
                id = parents[id];
            }
        }
        for id in around {
            let beside = tree.children(id).iter().chain([&id]);
            there.extend(beside.filter_map(|id| tree.element(*id)).flat_map(Part::of));
        }
        Self::among(css, tree, &there, screen)
    }

    fn among(css: &str, tree: &Tree, there: &HashSet<Part<'_>>, screen: &Screen) -> Self {
        let mut rules = Self::default();
        if css.is_empty() {
            return rules;
        }
        let mut reading = Reading {
            there,
            screen,
            known: HashMap::new(),
            order: 0,
            block: 0,
        };
        rules.read(css, true, &mut reading);
        if !rules.is_empty() {
            rules.places = Places::of(tree);
        }
        rules
    }

    fn read<'c>(&mut self, css: &'c str, is_sure: bool, reading: &mut Reading<'_, 'c>) {
        for (prelude, content) in blocks(css) {
            if prelude.starts_with('@') {
                match media::and(
                    Some(is_sure).filter(|sure| *sure),
                    reading.screen.fits(prelude),
                ) {
                    Some(false) => {}
                    // The sanitiser lets a few stand inside each other only.
                    fits => self.read(content, fits.is_some(), reading),
                }
                continue;
            }
            let declarations = declarations(content, &mut reading.order);
            if declarations.is_empty() {
                continue;
            }
            reading.block += 1;
            let hides = declarations.iter().any(Declaration::hides);
            let steps = u64::try_from(declarations.len()).unwrap_or(u64::MAX);
            let selectors = split_outside_strings(prelude, ',').map(str::trim);
            for selector in selectors.filter(|selector| can_match(selector, reading.there)) {
                // Selectors that say the same are one rule, so that an element has few.
                let index = *reading
                    .known
                    .entry((selector, is_sure))
                    .or_insert_with(|| self.add(selector, is_sure));
                let rule = &mut self.all[index];
                if std::mem::replace(&mut rule.block, reading.block) == reading.block {
                    // It stands in the list twice.
                    continue;
                }
                if hides {
                    self.hiding.insert(rule.selector.own.part());
                }
                if !self.can_do(steps) {
                    continue;
                }
                let own = &mut self.all[index].declarations;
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
    }

    /// Adds a rule without declarations and gives its index.
    fn add(&mut self, selector: &str, is_sure: bool) -> usize {
        let read = Selector::parse(selector);
        let is_sure = is_sure && read.is_some();
        // One that is not understood may be about anything.
        let selector = read.unwrap_or_default();
        let index = self.all.len();
        self.by_part
            .entry(selector.own.part())
            .or_default()
            .push(index);
        self.all.push(Rule {
            weight: selector.weight(),
            selector,
            is_sure,
            block: 0,
            declarations: Vec::new(),
        });
        index
    }

    fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// The same rules, and what is there and not seen all the same.
    pub(crate) fn with_sight(self, sight: Sight) -> Self {
        Self { sight, ..self }
    }

    pub(crate) const fn sight(&self) -> &Sight {
        &self.sight
    }

    /// Whether they took more than [`MAX_WORK`], so that something may be hidden that is not.
    pub(crate) fn are_over(&self) -> bool {
        self.work.get() > MAX_WORK
    }

    /// Whether something was left out that may be seen: it was too much work to find out, or depends on the screen.
    pub(crate) fn left_something_out(&self) -> bool {
        self.are_over() || self.left_out.get()
    }

    /// Whether there is room for `steps` more.
    fn can_do(&self, steps: u64) -> bool {
        self.work.set(self.work.get().saturating_add(steps));
        !self.are_over()
    }

    /// Everything that is said about the element `id`, here and in its attributes `style` and `hidden`.
    pub(crate) fn of<'a>(&'a self, id: NodeId, tree: &'a Tree) -> Declarations<'a> {
        let Some(element) = tree.element(id) else {
            return Declarations::default();
        };
        let own = Declarations::parse(element.attr("style").unwrap_or_default());
        // The weakest: any `display` is stronger.
        let attribute = element.attr("hidden").map(|_| ("display", "none", false));
        if self.is_empty() {
            return own.over(attribute.into_iter());
        }
        let Some(mut found) = self.found(id, tree) else {
            let hidden = self.may_hide(id, tree).then_some(("display", "none", true));
            // As strong as a rule can say it.
            return own.over(attribute.into_iter().chain(hidden));
        };
        let mut unsure = Vec::new();
        for (name, hides) in HIDING {
            let has_attribute = attribute.is_some_and(|(own, ..)| own == name);
            let hidden = hidden(name, hides, has_attribute, &own, &found);
            if hidden.is_unsure {
                unsure.push(name);
            }
        }
        if !unsure.is_empty() && has_content(id, tree) {
            self.left_out.set(true);
        }
        found.retain(|found| found.rule.is_sure);
        found.sort_by_key(Found::strength);
        let found = found
            .into_iter()
            .map(|Found { declaration: d, .. }| (d.name, &*d.value, d.is_important));
        let own = own.over(attribute.into_iter().chain(found));
        unsure.into_iter().fold(own, |own, name| {
            own.under(name, if name == "display" { "none" } else { "hidden" })
        })
    }

    /// The properties of [`HIDING`] by which the element `id` is hidden whatever `may` count of the rules says. Its own `style` can
    /// say so already.
    pub(crate) fn hides(&self, id: NodeId, tree: &Tree) -> [bool; 2] {
        let Some(element) = tree.element(id) else {
            return [false; 2];
        };
        let Some(found) = self.found(id, tree) else {
            return [self.of(id, tree).is_hidden(), false];
        };
        let has_attribute = element.attr("hidden").is_some();
        let own = Declarations::parse(element.attr("style").unwrap_or_default());
        HIDING.map(|(name, hides)| {
            let has_attribute = has_attribute && name == "display";
            hidden(name, hides, has_attribute, &own, &found).is_so
        })
    }

    /// Whether a rule that hides something ends with what the element `id` has.
    fn may_hide(&self, id: NodeId, tree: &Tree) -> bool {
        let element = tree.element(id);
        element.is_some_and(|element| {
            let parts = Part::of(element);
            parts.iter().any(|part| self.hiding.contains(part))
        })
    }

    /// What the rules say about the element `id`. `None` when that is too much work.
    fn found(&self, id: NodeId, tree: &Tree) -> Option<Vec<Found<'_>>> {
        if self.are_over() {
            return None;
        }
        let mut found = Vec::new();
        let is = |part: &Compound, id: NodeId| match tree.element(id) {
            Some(element) => self
                .can_do(part.cost(element))
                .then(|| part.fits(id, tree, &self.places)),
            None => Some(false),
        };
        for index in Part::of(tree.element(id)?)
            .iter()
            .filter_map(|part| self.by_part.get(part))
            .flatten()
        {
            let rule = &self.all[*index];
            if rule.selector.fits(id, &self.places, &is)? {
                let steps = u64::try_from(rule.declarations.len()).unwrap_or(u64::MAX);
                if !self.can_do(steps) {
                    return None;
                }
                let declarations = rule.declarations.iter();
                found.extend(declarations.map(|declaration| Found { rule, declaration }));
            }
        }
        Some(found)
    }
}

/// While a sheet is read.
struct Reading<'a, 'c> {
    /// What the elements have that the rules are for.
    there: &'a HashSet<Part<'a>>,
    screen: &'a Screen,
    /// The rules by their selectors, and whether they are sure.
    known: HashMap<(&'c str, bool), usize>,
    /// How many declarations there were.
    order: usize,
    /// The number of the block.
    block: usize,
}

/// Whether what is `found` and its `own` style hide an element by the property `name`, of which `hides` tells what a value does.
fn hidden(
    name: &str,
    hides: Hides,
    has_attribute: bool,
    own: &Declarations<'_>,
    found: &[Found<'_>],
) -> Hidden {
    let about = || found.iter().filter(|found| found.declaration.name == name);
    let own = own.iter().filter(|(own, ..)| *own == name).last();
    let own = own.map(|(_, value, important)| ((important, true, (0, 0, 0), 0), hides(value)));
    let strongest = about()
        .filter(|found| found.rule.is_sure)
        .map(|found| (found.strength(), hides(&found.declaration.value)))
        .chain(own)
        .max_by_key(|(strength, _)| *strength);
    let is_so = strongest.map_or(has_attribute, |(_, hides)| hides);
    let is_unsure = about().any(|found| {
        !found.rule.is_sure
            && strongest.is_none_or(|(strength, _)| found.strength() > strength)
            && hides(&found.declaration.value) != is_so
    });
    Hidden { is_so, is_unsure }
}

/// Whether there is something to see in `id`: text or a picture.
fn has_content(id: NodeId, tree: &Tree) -> bool {
    let mut inside = vec![id];
    while let Some(id) = inside.pop() {
        match tree.node(id) {
            Node::Text(text) if !text.trim().is_empty() => return true,
            Node::Text(_) => {}
            Node::Element(element) if element.name == "img" => return true,
            Node::Element(element) => inside.extend(&element.children),
        }
    }
    false
}

/// The declarations of a rule that are read, each property once as it counts, with their places from `order` on.
fn declarations(content: &str, order: &mut usize) -> Vec<Declaration> {
    let mut all = Vec::<Declaration>::new();
    // The strongest come last.
    for (name, value, is_important) in Declarations::parse(content).iter() {
        let Some(name) = PROPERTIES.iter().find(|known| **known == name) else {
            continue;
        };
        *order += 1;
        // In its new place: a shorthand between the two came later than the first.
        all.retain(|own| own.name != *name);
        all.push(Declaration {
            name,
            value: value.into(),
            is_important,
            order: *order,
        });
    }
    all
}

/// The longest style sheet Gmail reads: it drops an element that is longer, and those after it.
const MAX_SHEET_BYTES: usize = 8192;

/// `css` without what does nothing in `tree`, or harm: selectors that ask for classes, ids or
/// elements that are not there, and pictures (`url()`), for which Gmail drops a whole sheet.
pub(crate) fn needed(css: &str, tree: &Tree) -> String {
    let mut out = String::new();
    add_needed(css, &Part::all_of(tree), &mut out);
    out
}

fn add_needed(css: &str, there: &HashSet<Part<'_>>, out: &mut String) {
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
        let rules = Rules::parse(safe.css(), &tree, &Screen::COMPUTER);
        let parents = tree.parents();
        let is_x = |id: &NodeId| {
            let element = tree.element(*id);
            element.is_some_and(|element| element.attr("id") == Some("x"))
        };
        let id = (0..parents.len()).find(is_x).unwrap();
        let found = rules.of(id, &tree);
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
            (".mid > p{color:red}", Some("red")),
            (".out > p{color:red}", None),
            ("p:first-child{color:red}p{color:blue}", Some("red")),
            ("p[class]{color:red}", Some("red")),
            ("@media (max-width:9px){p{color:red}}", None),
            ("@media screen{p{color:red}}", Some("red")),
            (
                "@media screen{@media (min-width:480px){p{color:red}}}",
                Some("red"),
            ),
            (
                "p{color:red}@media (max-width:600px){p{color:blue}}",
                Some("red"),
            ),
            // Only on some screens.
            (
                "p{color:red}@media (min-width:1200px){p{color:blue}}",
                Some("red"),
            ),
            // A property that a block has twice, or a list a selector.
            ("p{color:red;color:blue}", Some("blue")),
            ("p{color:red !important;color:blue}", Some("red")),
            ("p,p{color:red}p,p{color:blue}", Some("blue")),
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

    /// Reads the look of every element of `html`: the rules, and how many elements are hidden.
    fn read_all(css: &str, html: &str) -> (Rules, usize) {
        let tree = Tree::parse(html);
        let rules = Rules::parse(css, &tree, &Screen::COMPUTER);
        let is_hidden = |id: &NodeId| rules.of(*id, &tree).is_hidden();
        let hidden = (0..tree.parents().len()).filter(is_hidden).count();
        (rules, hidden)
    }

    /// `count` rules made by `rule`, and an element that has all the classes `b0`, `b1`…, so that they are not left out.
    fn many(count: usize, rule: impl Fn(usize) -> String) -> (String, String) {
        let names = joined(count, |n| format!("b{n} "));
        (joined(count, rule), format!("<i class='{names}'></i>"))
    }

    fn joined(count: usize, part: impl Fn(usize) -> String) -> String {
        (0..count).map(part).collect::<Vec<_>>().concat()
    }

    #[test]
    fn twice_the_elements_are_twice_the_work_up_to_the_limit() {
        let kinds: [fn(usize) -> String; 4] = [
            |n| format!(".b{n} .c{{color:red}}"),
            |n| format!(".b{n}.c{{color:red}}"),
            |n| format!("p.c .b{n} .c{{color:red}}"),
            |n| format!(".b{n} p{{color:red}}"),
        ];
        for kind in kinds {
            let (css, names) = many(100, kind);
            let work = |elements: usize| {
                let html = format!("{names}{}", "<p class=c>x</p>".repeat(elements));
                let (rules, _) = read_all(&css, &html);
                assert!(!rules.are_over());
                rules.work.get()
            };
            // The first has in it what reading the sheet costs.
            let (first, second, third) = (work(1_000), work(2_000), work(3_000));
            assert!(
                second - first >= 100 * 1_000,
                "{css}: a rule was not counted"
            );
            assert_eq!(third - second, second - first, "{css}");
        }
    }

    #[test]
    fn no_rule_is_looked_at_beyond_the_limit() {
        // The last one is a single step of any size: every class asked for, in a list of any length.
        let (css, names) = many(3_000, |n| format!(".b{n} .c{{color:red}}"));
        let simple = joined(3_000, |n| format!("p.b{n}.c{{color:red}}"));
        let long = format!("{}{{color:red}}", ".c".repeat(100_000));
        for (css, class) in [(css, "c"), (simple, "c"), (long, &*"c ".repeat(1_000))] {
            let html = |elements: usize| {
                let one = format!("<p class='{class}'>x</p>");
                format!("{names}{}", one.repeat(elements))
            };
            let (once, _) = read_all(&css, &html(3_000));
            let (twice, _) = read_all(&css, &html(6_000));
            assert!(once.are_over() && twice.are_over());
            // The step that did not fit any more is counted, not done; after it there is none.
            assert_eq!(once.work.get(), twice.work.get());
        }
    }

    #[test]
    fn a_declaration_taken_is_work() {
        // Given to the rule, compared with the element, taken for it.
        let (one, _) = read_all("p{color:red}", "<p>x</p>");
        let (three, _) = read_all("p{color:red;width:1px;height:1px}", "<p>x</p>");
        assert_eq!((one.work.get(), three.work.get()), (1 + 1 + 1, 3 + 1 + 3));
    }

    #[test]
    fn a_block_costs_what_it_says_not_how_often() {
        // The first is what a reviewer found: 9 seconds for 418 KB, and nothing was counted.
        let often = format!(
            "{}p{{{}}}",
            "p,".repeat(80_000),
            joined(20_000, |n| format!("width:{n}px;"))
        );
        let tree = Tree::parse("<p>x</p>");
        let rules = Rules::parse(&often, &tree, &Screen::COMPUTER);
        assert_eq!(rules.work.get(), 1);
        assert_eq!(rules.of(1, &tree).get("width"), Some("19999px"));
        // Selectors that are not the same are counted, each with every declaration.
        let (selectors, names) = many(1_000, |n| format!(".b{n},"));
        let block = joined(20, |n| format!("{}:1px;", PROPERTIES[n]));
        let html = format!("{names}<p>x</p><b>x</b>");
        let work = |css: &str| {
            let rules = Rules::parse(css, &Tree::parse(&html), &Screen::COMPUTER);
            rules.work.get()
        };
        let once = format!("{selectors}p{{{block}}}");
        assert_eq!(work(&once), 1_001 * 20);
        assert_eq!(work(&once.repeat(3)), 3 * 1_001 * 20);
        let (rules, hidden) = read_all(&(once.repeat(250) + "p{display:none}"), &html);
        assert!(rules.are_over());
        assert_eq!(hidden, 1);
    }

    #[test]
    fn beyond_the_limit_what_may_be_hidden_is_hidden() {
        let (css, names) = many(3_000, |n| format!(".b{n} .c{{color:red}}"));
        let much = format!("{names}{}", "<p class=c>x</p>".repeat(3_000));
        // Hidden by a rule that would not match, by one that does, and by one that a stronger one overrules.
        for rule in ["b .h{display:none}", ".h{display:none}.h{display:block}"] {
            for (own, hidden) in [
                ("", 1),
                ("display:block", 1),
                // Nothing a sheet says is stronger.
                ("display:block !important", 0),
            ] {
                let html = format!("{much}<b></b><u class=h style='{own}'>x</u><u>y</u>");
                let (rules, found) = read_all(&format!("{css}{rule}"), &html);
                assert!(rules.are_over());
                assert_eq!(found, hidden, "{rule} {own}");
            }
        }
    }

    #[test]
    fn rules_for_what_is_not_there_cost_nothing() {
        let css = joined(3_000, |n| format!(".b{n} .c,p.b{n},#b{n} p{{color:red}}"));
        let html = "<p class=c>x</p>".repeat(3_000);
        let (rules, _) = read_all(&css, &html);
        assert!(rules.is_empty() && rules.work.get() == 0);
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

    /// The words that are seen, and whether something that may be seen was left out.
    fn seen(css: &str, html: &str) -> (String, bool) {
        let read = crate::Fragment::from_mail(&format!("<style>{css}</style>{html}"));
        let text = read.fragment.text().split_whitespace().collect::<Vec<_>>();
        (text.join(" "), read.is_cut)
    }

    #[test]
    fn what_a_computer_does_not_show_is_not_read() {
        for (css, html, expected) in [
            (
                "@media all{.s{display:none}}",
                "<p class=s>s</p><p>x</p>",
                "x",
            ),
            (
                "section>.s{display:none}",
                "<section><p class=s>s</p></section><p class=s>x</p>",
                "x",
            ),
            (
                ".x + .s{display:none}",
                "<p class=x>x</p><p class=s>s</p><p class=s>y</p>",
                "x y",
            ),
            (
                ".x ~ .s{display:none}",
                "<p class=x>x</p><p>y</p><p class=s>s</p>",
                "x y",
            ),
            (
                "p:nth-child(2n){display:none}",
                "<p>x</p><p>s</p><p>y</p><p>s</p>",
                "x y",
            ),
            ("p:not(.x){display:none}", "<p class=x>x</p><p>s</p>", "x"),
            (
                "p[align=right]{display:none}",
                "<p>x</p><p align=RIGHT>s</p>",
                "x",
            ),
            // The two blocks of a newsletter.
            (
                ".phone{display:none}@media (max-width:600px){.phone{display:block!important}.computer{display:none!important}}",
                "<div class=phone>s</div><div class=computer>x</div>",
                "x",
            ),
            (
                ".computer{display:none}@media (min-width:600px){.computer{display:block!important}.phone{display:none!important}}",
                "<div class=phone>s</div><div class=computer>x</div>",
                "x",
            ),
            (
                "",
                "<div style='visibility:hidden'>s<b style='visibility:visible'>x</b></div>",
                "x",
            ),
            (
                ".s{visibility:hidden}",
                "<div class=s>s<b>s</b><img src='cid:a' alt=s></div>x",
                "x",
            ),
            (".s{opacity:0}", "<div class=s>s</div>x", "x"),
            // What a message says last about it counts, as in a browser.
            (
                "",
                "<p hidden style='display:block'>x</p><p hidden>s</p>",
                "x",
            ),
            ("p{display:block}", "<p hidden>x</p>", "x"),
            (
                ".s{display:none}",
                "<p class=s style='display:revert-layer'>s</p>x",
                "x",
            ),
        ] {
            assert_eq!(
                seen(css, html),
                (expected.to_owned(), false),
                "{css} {html}"
            );
        }
    }

    #[test]
    fn hidden_is_hidden_on_every_element() {
        for (html, expected) in [
            ("<ul><li hidden>s</li><li>x</li></ul>", "- x"),
            ("<ul hidden><li>s</li></ul>x", "x"),
            ("<table hidden><tr><td>s</td></tr></table>x", "x"),
            (
                "<table><tr hidden><td>s</td></tr><tr><td>x</td></tr></table>",
                "x",
            ),
            ("<table><tr><td hidden>s</td><td>x</td></tr></table>", "x"),
            (
                "<table><tbody hidden><tr><td>s</td></tr></tbody></table>x",
                "x",
            ),
            (
                "<table><caption hidden>s</caption><tr><td>x</td></tr></table>",
                "x",
            ),
            ("<blockquote hidden>s</blockquote>x", "x"),
            ("<pre hidden>s</pre>x", "x"),
            ("<b hidden>s</b>x", "x"),
            ("<p hidden>s</p>x", "x"),
        ] {
            assert_eq!(seen("", html), (expected.to_owned(), false), "{html}");
        }
    }

    #[test]
    fn what_depends_on_the_screen_is_left_out_and_that_is_said() {
        let html = "<p class=s>s</p><p>x</p>";
        for css in [
            "@media (min-width:1300px){.s{display:none}}",
            "@media (min-width:1300px){.s{visibility:hidden}}",
            ".s{display:none}@media (max-width:1300px){.s{display:block}}",
        ] {
            assert_eq!(seen(css, html), ("x".to_owned(), true), "{css}");
            // Where nothing is in it, nothing is missing.
            assert_eq!(
                seen(css, "<p class=s> </p><p>x</p>"),
                ("x".to_owned(), false),
                "{css}"
            );
        }
        for css in [
            // Something stronger says it whatever the screen is.
            "@media (min-width:1300px){.s{display:none}}p.s{display:block}",
            // It has nothing to do with being hidden.
            "@media (min-width:1300px){.s{display:block;color:red}}",
        ] {
            assert_eq!(seen(css, html), ("s x".to_owned(), false), "{css}");
        }
    }

    #[test]
    fn a_selector_that_is_not_understood_may_be_about_anything() {
        let tree = Tree::parse("<p>x</p><b>y</b>");
        for (css, hidden) in [
            ("p:has(b){display:none}", 3),
            ("p:has(b){color:red}", 0),
            ("p:has(b){display:none}*{display:block!important}", 0),
        ] {
            let rules = Rules::parse(css, &tree, &Screen::ANY);
            let count = |ids: std::ops::Range<NodeId>| {
                ids.filter(|id| rules.of(*id, &tree).is_hidden()).count()
            };
            // The root is an element as well.
            assert_eq!(count(0..5), hidden, "{css}");
            assert_eq!(rules.left_something_out(), hidden > 0, "{css}");
            // That is no reason to write into the message that it is hidden.
            assert!(
                (0..5).all(|id| rules.hides(id, &tree) == [false; 2]),
                "{css}"
            );
        }
    }
}
