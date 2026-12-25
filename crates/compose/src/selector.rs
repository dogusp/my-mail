//! Selectors as the sanitiser writes them, and whether an element is what one asks for.
//!
//! All that the sanitiser lets through is understood: names, classes, ids, attributes, what an element is in
//! or beside, how it is counted among its siblings, and `:not()`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cssparser::{ParseError, Parser, Token, parse_nth};

use crate::markup::{Element, Node, NodeId, ROOT, Tree};

/// The most parts a selector has that is understood. No program writes one near it; each may be looked for inside the last.
const MAX_PARTS: usize = 32;

/// Something a selector asks for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Part<'a> {
    Any,
    Name(Cow<'a, str>),
    Class(Cow<'a, str>),
    Id(Cow<'a, str>),
}

impl<'a> Part<'a> {
    /// Everything a selector can ask for that `element` has, each once.
    pub(crate) fn of(element: &'a Element) -> HashSet<Self> {
        let classes = element.attr("class").unwrap_or_default();
        let classes = classes.split_ascii_whitespace();
        [Self::Any, Self::Name(element.name.as_str().into())]
            .into_iter()
            .chain(classes.map(|class| Self::Class(class.into())))
            .chain(element.attr("id").map(|id| Self::Id(id.into())))
            .collect()
    }

    /// Everything a selector can ask for that is in `tree`.
    pub(crate) fn all_of(tree: &'a Tree) -> HashSet<Self> {
        tree.elements().flat_map(Self::of).collect()
    }
}

/// Ids, classes and names in a selector.
pub(crate) type Weight = (usize, usize, usize);

/// Where an element stands among its siblings.
#[derive(Debug, Clone, Copy)]
struct Place {
    parent: NodeId,
    /// The element before it.
    before: Option<NodeId>,
    /// Its number by each [`Count`], from 1.
    numbers: [u32; 4],
}

/// How siblings are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Count {
    FromStart,
    FromEnd,
    /// Those with its name only.
    OfTypeFromStart,
    OfTypeFromEnd,
}

/// Where every node of a tree stands.
#[derive(Debug, Default)]
pub(crate) struct Places(Vec<Place>);

impl Places {
    pub(crate) fn of(tree: &Tree) -> Self {
        let parents = tree.parents();
        let alone = |parent| Place {
            parent,
            before: None,
            numbers: [1; 4],
        };
        let mut places = parents.iter().copied().map(alone).collect::<Vec<_>>();
        for id in 0..places.len() {
            let children = || {
                let children = tree.children(id).iter().copied();
                children.filter_map(|child| Some((child, tree.element(child)?.name.as_str())))
            };
            let mut before = None;
            let mut count =
                |ids: &mut dyn Iterator<Item = (NodeId, &str)>, all: Count, own: Count| {
                    let mut of_type = HashMap::<String, u32>::new();
                    for (number, (child, name)) in (1..).zip(ids) {
                        let same = match of_type.get_mut(name) {
                            Some(same) => {
                                *same += 1;
                                *same
                            }
                            None => *of_type.entry(name.to_owned()).or_insert(1),
                        };
                        places[child].numbers[all as usize] = number;
                        places[child].numbers[own as usize] = same;
                    }
                };
            count(&mut children(), Count::FromStart, Count::OfTypeFromStart);
            let mut backwards = children().collect::<Vec<_>>();
            backwards.reverse();
            count(
                &mut backwards.iter().copied(),
                Count::FromEnd,
                Count::OfTypeFromEnd,
            );
            for (child, _) in backwards.into_iter().rev() {
                places[child].before = before.replace(child);
            }
        }
        Self(places)
    }

    fn number(&self, id: NodeId, count: Count) -> i64 {
        i64::from(self.0[id].numbers[count as usize])
    }

    fn parent(&self, id: NodeId) -> Option<NodeId> {
        (id != ROOT).then(|| self.0[id].parent)
    }
}

/// What stands between two parts of a selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relation {
    /// ` `
    Inside,
    /// `>`
    Child,
    /// `+`
    Next,
    /// `~`
    Later,
}

/// A selector.
#[derive(Debug, Default)]
pub(crate) struct Selector {
    /// What the element has to be.
    pub(crate) own: Compound,
    /// What it has to be in or after, the nearest first, each with how the one before it stands to it.
    others: Vec<(Relation, Compound)>,
}

/// A part of a selector about one element (`p.note:first-child`).
#[derive(Debug, Default)]
pub(crate) struct Compound {
    element: Option<String>,
    classes: Vec<String>,
    ids: Vec<String>,
    attributes: Vec<Attribute>,
    states: Vec<State>,
    /// `:not(…)`
    unlike: Vec<Compound>,
}

/// `[name="value"]`.
#[derive(Debug)]
struct Attribute {
    name: String,
    /// How the value compares, and with what; without it the attribute has to be there.
    value: Option<(Comparison, String)>,
    ignores_case: bool,
}

#[derive(Debug, Clone, Copy)]
enum Comparison {
    Is,
    /// `~=`
    HasWord,
    /// `|=`
    IsOrGoesOn,
    /// `^=`
    Starts,
    /// `$=`
    Ends,
    /// `*=`
    Contains,
}

/// A pseudo-class.
#[derive(Debug)]
enum State {
    /// What only the reader can bring about: hovering, or having visited a link.
    Never,
    Link,
    Empty,
    /// The numbers `step * n + offset`.
    Number(Count, i64, i64),
    /// The first and the last at once.
    Only(Count, Count),
}

/// Attributes whose values HTML compares without regard to case, among those the sanitiser keeps.
const CASELESS: &[&str] = &[
    "align", "bgcolor", "clear", "color", "dir", "face", "hreflang", "lang", "noshade", "nowrap",
    "rel", "rules", "scope", "target", "text", "type", "valign",
];

impl Attribute {
    fn fits(&self, element: &Element) -> bool {
        let Some(own) = element.attr(&self.name) else {
            return false;
        };
        let Some((comparison, wanted)) = &self.value else {
            return true;
        };
        let (own, wanted) = if self.ignores_case {
            (own.to_ascii_lowercase(), wanted.to_ascii_lowercase())
        } else {
            (own.to_owned(), wanted.clone())
        };
        let wanted = wanted.as_str();
        match comparison {
            Comparison::Is => own == wanted,
            Comparison::HasWord => own.split_ascii_whitespace().any(|word| word == wanted),
            Comparison::IsOrGoesOn => own
                .strip_prefix(wanted)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('-')),
            // Nothing contains an empty value.
            _ if wanted.is_empty() => false,
            Comparison::Starts => own.starts_with(wanted),
            Comparison::Ends => own.ends_with(wanted),
            Comparison::Contains => own.contains(wanted),
        }
    }
}

impl State {
    fn fits(&self, id: NodeId, element: &Element, tree: &Tree, places: &Places) -> bool {
        let is_first = |count: &Count| places.number(id, *count) == 1;
        match self {
            Self::Never => false,
            Self::Only(start, end) => is_first(start) && is_first(end),
            Self::Link => element.name == "a" && element.attr("href").is_some(),
            Self::Empty => element
                .children
                .iter()
                .all(|child| matches!(tree.node(*child), Node::Text(text) if text.is_empty())),
            Self::Number(count, step, offset) => {
                let beyond = places.number(id, *count) - offset;
                match step {
                    0 => beyond == 0,
                    step => beyond % step == 0 && beyond / step >= 0,
                }
            }
        }
    }
}

impl Compound {
    pub(crate) fn fits(&self, id: NodeId, tree: &Tree, places: &Places) -> bool {
        let Some(element) = tree.element(id) else {
            return false;
        };
        let has_class = |class: &String| {
            let classes = element.attr("class").unwrap_or_default();
            classes.split_ascii_whitespace().any(|own| own == class)
        };
        self.element
            .as_ref()
            .is_none_or(|name| *name == element.name)
            && self.ids.iter().all(|id| element.attr("id") == Some(id))
            && self.classes.iter().all(has_class)
            && self.attributes.iter().all(|own| own.fits(element))
            && self
                .states
                .iter()
                .all(|state| state.fits(id, element, tree, places))
            && !self.unlike.iter().any(|not| not.fits(id, tree, places))
    }

    /// What few elements have of what it asks for.
    pub(crate) fn part(&self) -> Part<'static> {
        match (self.ids.first(), self.classes.last(), &self.element) {
            (Some(id), _, _) => Part::Id(id.clone().into()),
            (None, Some(class), _) => Part::Class(class.clone().into()),
            (None, None, Some(name)) => Part::Name(name.clone().into()),
            (None, None, None) => Part::Any,
        }
    }

    /// The steps [`fits`](Self::fits) takes: all it asks for is looked for in the element's list.
    pub(crate) fn cost(&self, element: &Element) -> u64 {
        let bytes = |name: &str| element.attr(name).map_or(0, str::len);
        let list = 1 + (bytes("class") + bytes("id")) / 16;
        let names = self.classes.len() + self.ids.len();
        let values = self.attributes.iter().map(|own| 1 + bytes(&own.name) / 16);
        let steps = list
            .saturating_mul(names.max(1))
            .saturating_add(values.sum::<usize>())
            .saturating_add(self.states.len());
        let steps = u64::try_from(steps).unwrap_or(u64::MAX);
        let unlike = self.unlike.iter().map(|not| not.cost(element));
        unlike.fold(steps, u64::saturating_add)
    }

    fn weight(&self) -> Weight {
        let own = (
            self.ids.len(),
            self.classes.len() + self.attributes.len() + self.states.len(),
            usize::from(self.element.is_some()),
        );
        self.unlike.iter().map(Self::weight).fold(own, add)
    }
}

fn add(one: Weight, other: Weight) -> Weight {
    (one.0 + other.0, one.1 + other.1, one.2 + other.2)
}

/// What comparing an element with the rest of a selector says about where else to look, so that each place is looked at only
/// once for each part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Yes,
    /// An earlier sibling may fit.
    TrySibling,
    /// Something further out may fit.
    TryOutside,
    No,
}

impl Selector {
    /// Reads a selector; `None` when it has something in it that is not understood.
    pub(crate) fn parse(selector: &str) -> Option<Self> {
        let mut input = Parser::new(selector);
        // Each with how it stands to the one before it.
        let mut parts = Vec::new();
        let mut relation = Relation::Inside;
        let mut current = Compound::default();
        let mut is_named = false;
        let mut spaced = false;
        while let Ok(token) = input.next_including_whitespace().cloned() {
            let sign = match &token {
                Token::WhiteSpace(_) => {
                    spaced = true;
                    continue;
                }
                Token::Delim('>') => Some(Relation::Child),
                Token::Delim('+') => Some(Relation::Next),
                Token::Delim('~') => Some(Relation::Later),
                _ => None,
            };
            if sign.is_some() || (spaced && is_named) {
                if !is_named || parts.len() + 1 >= MAX_PARTS {
                    return None;
                }
                parts.push((relation, std::mem::take(&mut current)));
                relation = sign.unwrap_or(Relation::Inside);
                is_named = false;
            }
            spaced = false;
            if sign.is_none() {
                current.add(&token, &mut input, is_named, true)?;
                is_named = true;
            }
        }
        if !is_named {
            return None;
        }
        let mut others = Vec::with_capacity(parts.len());
        for (outer, part) in parts.into_iter().rev() {
            others.push((relation, part));
            relation = outer;
        }
        Some(Self {
            own: current,
            others,
        })
    }

    pub(crate) fn weight(&self) -> Weight {
        let others = self.others.iter().map(|(_, other)| other.weight());
        others.fold(self.own.weight(), add)
    }

    /// Whether the element `id` is what it asks for. `is` compares one element with one part, or gives `None` when that is too
    /// much; so does this then.
    pub(crate) fn fits(
        &self,
        id: NodeId,
        places: &Places,
        is: &dyn Fn(&Compound, NodeId) -> Option<bool>,
    ) -> Option<bool> {
        Some(is(&self.own, id)? && others_fit(&self.others, id, places, is)? == Fit::Yes)
    }
}

fn others_fit(
    others: &[(Relation, Compound)],
    id: NodeId,
    places: &Places,
    is: &dyn Fn(&Compound, NodeId) -> Option<bool>,
) -> Option<Fit> {
    let Some(((relation, part), rest)) = others.split_first() else {
        return Some(Fit::Yes);
    };
    let goes_out = matches!(relation, Relation::Inside | Relation::Child);
    let mut place = id;
    loop {
        let next = if goes_out {
            places.parent(place)
        } else {
            places.0[place].before
        };
        let Some(next) = next else {
            return Some(if goes_out { Fit::No } else { Fit::TryOutside });
        };
        place = next;
        let fit = if is(part, place)? {
            others_fit(rest, place, places, is)?
        } else {
            Fit::TrySibling
        };
        match (fit, relation) {
            (Fit::Yes | Fit::No, _) | (_, Relation::Next) | (Fit::TryOutside, Relation::Later) => {
                return Some(fit);
            }
            (_, Relation::Child) => return Some(Fit::TryOutside),
            _ => {}
        }
    }
}

impl Compound {
    /// Adds what starts with `token`; `None` when it is not understood. `is_named` says that something is in it already.
    fn add(
        &mut self,
        token: &Token<'_>,
        input: &mut Parser<'_>,
        is_named: bool,
        may_negate: bool,
    ) -> Option<()> {
        match token {
            Token::Delim('*') if !is_named => {}
            Token::Ident(name) if !is_named => self.element = Some(name.to_string()),
            Token::IDHash(id) => self.ids.push(id.to_string()),
            Token::Delim('.') => match input.next_including_whitespace() {
                Ok(Token::Ident(class)) => self.classes.push(class.to_string()),
                _ => return None,
            },
            Token::SquareBracketBlock => self.attributes.push(nested(input, attribute)?),
            Token::Colon => match input.next_including_whitespace().ok()?.clone() {
                Token::Ident(name) => self.states.push(state(&name)?),
                Token::Function(name) if &*name == "not" && may_negate => {
                    self.unlike.push(nested(input, |input| {
                        let mut inner = Self::default();
                        let mut is_named = false;
                        while let Ok(token) = input.next().cloned() {
                            inner.add(&token, input, is_named, false)?;
                            is_named = true;
                        }
                        is_named.then_some(inner)
                    })?);
                }
                Token::Function(name) => {
                    let count = match &*name {
                        "nth-child" => Count::FromStart,
                        "nth-last-child" => Count::FromEnd,
                        "nth-of-type" => Count::OfTypeFromStart,
                        "nth-last-of-type" => Count::OfTypeFromEnd,
                        _ => return None,
                    };
                    let (step, offset) = nested(input, |input| parse_nth(input).ok())?;
                    self.states
                        .push(State::Number(count, step.into(), offset.into()));
                }
                _ => return None,
            },
            _ => return None,
        }
        Some(())
    }
}

fn state(name: &str) -> Option<State> {
    let first = |count| State::Number(count, 0, 1);
    Some(match name {
        "active" | "focus" | "hover" | "visited" => State::Never,
        "any-link" | "link" => State::Link,
        "empty" => State::Empty,
        "first-child" => first(Count::FromStart),
        "last-child" => first(Count::FromEnd),
        "only-child" => State::Only(Count::FromStart, Count::FromEnd),
        "first-of-type" => first(Count::OfTypeFromStart),
        "last-of-type" => first(Count::OfTypeFromEnd),
        "only-of-type" => State::Only(Count::OfTypeFromStart, Count::OfTypeFromEnd),
        _ => return None,
    })
}

/// The inside of `[name="value" i]`.
fn attribute(input: &mut Parser<'_>) -> Option<Attribute> {
    let name = input.expect_ident().ok()?.to_string();
    let mut ignores_case = CASELESS.contains(&&*name);
    let mut value = None;
    if !input.is_exhausted() {
        let comparison = match input.next().ok()? {
            Token::Delim('=') => Comparison::Is,
            Token::IncludeMatch => Comparison::HasWord,
            Token::DashMatch => Comparison::IsOrGoesOn,
            Token::PrefixMatch => Comparison::Starts,
            Token::SuffixMatch => Comparison::Ends,
            Token::SubstringMatch => Comparison::Contains,
            _ => return None,
        };
        value = Some((comparison, input.expect_ident_or_string().ok()?.to_string()));
        if !input.is_exhausted() {
            input.expect_ident_matching("i").ok()?;
            ignores_case = true;
        }
    }
    Some(Attribute {
        name,
        value,
        ignores_case,
    })
}

/// Reads the block or the function whose opening token was just read.
fn nested<'i, T>(
    input: &mut Parser<'i>,
    read: impl FnOnce(&mut Parser<'i>) -> Option<T>,
) -> Option<T> {
    let read = |input: &mut Parser<'i>| read(input).ok_or_else(|| ParseError::<()>::custom(()));
    input.parse_nested_block(read).ok()
}

/// Whether every name, class and id `selector` asks for is in `there`. What is in parentheses or
/// brackets is not looked at.
pub(crate) fn can_match(selector: &str, there: &HashSet<Part<'_>>) -> bool {
    let mut input = Parser::new(selector);
    while let Ok(token) = input.next().cloned() {
        let wanted = match token {
            Token::Ident(name) => Part::Name(name.to_string().into()),
            Token::IDHash(id) => Part::Id(id.to_string().into()),
            Token::Delim('.') => match input.expect_ident() {
                Ok(class) => Part::Class(class.to_string().into()),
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

#[cfg(test)]
mod tests {
    use my_mail_sanitize::{Policy, sanitize};
    use proptest::prelude::*;

    use super::*;

    /// The ids of the elements of `html` that `selector` matches, as the sanitiser writes both.
    fn matched(selector: &str, html: &str) -> Vec<String> {
        let safe = sanitize(
            &format!("<style>{selector}{{color:red}}</style>{html}"),
            &Policy::for_writing(),
        );
        let selector = safe.css().split('{').next().unwrap();
        let tree = Tree::parse(safe.body());
        let places = Places::of(&tree);
        let selector = Selector::parse(selector).expect(selector);
        let ids = (0..tree.parents().len()).filter(|id| {
            let is = |part: &Compound, id| Some(part.fits(id, &tree, &places));
            selector.fits(*id, &places, &is) == Some(true)
        });
        ids.filter_map(|id| Some(tree.element(id)?.attr("id")?.to_owned()))
            .collect()
    }

    const PAGE: &str = "<div id=a class='o k'><p id=b>1</p>text<p id=c class=k>2</p><b id=d></b>\
                        <p id=e class='one two-three'><i id=f><a id=g href='https://example.com'>x</a></i></p></div>\
                        <p id=h align=CENTER>3</p><a id=j>y</a><p id=k lang=en-GB> </p>";

    #[test]
    fn every_kind_of_selector_is_understood() {
        for (selector, expected) in [
            ("p", "b c e h k"),
            ("div p", "b c e"),
            ("div > i", ""),
            ("p > i", "f"),
            ("div > p > i a", "g"),
            ("p + p", "c"),
            ("p ~ p", "c e k"),
            ("b + p i", "f"),
            ("#a ~ p", "h k"),
            (".o.k > .k", "c"),
            ("p:first-child", "b"),
            ("p:last-child", "e k"),
            ("i:only-child", "f"),
            ("p:only-child", ""),
            ("p:first-of-type", "b h"),
            ("p:last-of-type", "e k"),
            ("b:only-of-type", "d"),
            ("div > :nth-child(2)", "c"),
            ("div > :nth-child(odd)", "b d"),
            ("div > :nth-child(-n+2)", "b c"),
            ("div > :nth-child(n+3)", "d e"),
            ("div > :nth-last-child(1)", "e"),
            ("div > p:nth-of-type(3)", "e"),
            ("div > p:nth-last-of-type(3)", "b"),
            ("p:empty", ""),
            ("b:empty", "d"),
            ("a:link", "g"),
            ("a:any-link", "g"),
            ("a:hover", ""),
            ("a:not(:visited)", "g j"),
            ("div > :not(p)", "d"),
            ("p:not(.k):not(#h)", "b e k"),
            ("[class]", "a c e"),
            ("[class=\"one two-three\"]", "e"),
            ("[class~=one]", "e"),
            ("[class~='']", ""),
            ("[class|=one]", ""),
            ("[lang|=en]", "k"),
            ("[lang|=EN]", "k"),
            ("[class^=one]", "e"),
            ("[class^='']", ""),
            ("[class$=three]", "e"),
            ("[class*='e t']", "e"),
            ("[class*=ONE]", ""),
            ("[class*=ONE i]", "e"),
            ("[align=center]", "h"),
            ("body > p", "h k"),
            ("* > p", "b c e h k"),
        ] {
            assert_eq!(matched(selector, PAGE).join(" "), expected, "{selector}");
        }
    }

    #[test]
    fn the_nearest_that_fits_is_not_always_the_right_one() {
        // The inner `b` is no child of `.x`, the outer one is.
        let html = "<div class=x><b><b><i id=i>1</i></b></b></div>";
        assert_eq!(matched(".x > b i", html), ["i"]);
        // The same among siblings.
        let html = "<div><p class=x></p><p></p><p></p><i id=i>1</i></div>";
        assert_eq!(matched(".x + p ~ i", html), ["i"]);
        assert_eq!(matched(".x + i", html), [""; 0]);
        // And from siblings outwards.
        let html = "<div><p class=x></p><b><p></p><b><p></p><i id=i>1</i></b></b></div>";
        assert_eq!(matched(".x + b p ~ i", html), ["i"]);
    }

    #[test]
    fn what_is_not_understood_is_said() {
        for selector in [
            "",
            ">",
            "> a",
            "a >",
            "a > > b",
            "a::after",
            "a:is(b)",
            "a:not(:not(b))",
            "a:not()",
            "a b(",
            "1a",
            "a..b",
            "a.b c d()",
            "[",
            "[a!=b]",
            "[a=b c]",
            "a|b",
            "ab*",
        ] {
            assert!(Selector::parse(selector).is_none(), "{selector}");
        }
        assert!(Selector::parse(&["p"; MAX_PARTS].join(" ")).is_some());
        assert!(Selector::parse(&["p"; MAX_PARTS + 1].join(" ")).is_none());
        // However long, it ends.
        assert!(Selector::parse(&"p+".repeat(100_000)).is_none());
    }

    #[test]
    fn what_weighs_more_is_stronger() {
        for (selector, weight) in [
            ("*", (0, 0, 0)),
            ("p > .a + #b ~ i", (1, 1, 2)),
            ("a[href]:link", (0, 2, 1)),
            ("p:not(#a.b)", (1, 1, 1)),
            ("p:only-child", (0, 1, 1)),
        ] {
            assert_eq!(
                Selector::parse(selector).unwrap().weight(),
                weight,
                "{selector}"
            );
        }
    }

    /// The same, trying everything.
    fn slowly(others: &[(Relation, Compound)], id: NodeId, tree: &Tree, places: &Places) -> bool {
        let Some(((relation, part), rest)) = others.split_first() else {
            return true;
        };
        let step = |id: NodeId| match relation {
            Relation::Inside | Relation::Child => places.parent(id),
            Relation::Next | Relation::Later => places.0[id].before,
        };
        let most = match relation {
            Relation::Child | Relation::Next => 1,
            _ => usize::MAX,
        };
        std::iter::successors(step(id), |id| step(*id))
            .take(most)
            .any(|id| part.fits(id, tree, places) && slowly(rest, id, tree, places))
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn looking_once_finds_what_trying_everything_finds(
            selector in "[abp]([ >+~][abp*]){0,5}",
            html in "(<(b|p|/b|/p|a|/a)>){0,40}",
        ) {
            let tree = Tree::parse(&html);
            let places = Places::of(&tree);
            let selector = Selector::parse(&selector).unwrap();
            for id in 0..tree.parents().len() {
                let is = |part: &Compound, id| Some(part.fits(id, &tree, &places));
                let expected = selector.own.fits(id, &tree, &places)
                    && slowly(&selector.others, id, &tree, &places);
                prop_assert_eq!(selector.fits(id, &places, &is), Some(expected));
            }
        }
    }
}
