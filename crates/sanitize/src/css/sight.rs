//! What is seen of a message, for its text for a screen reader: what is not on the screen is not read
//! aloud either. Styles are applied here as a browser does, as far as that can be told without laying the
//! message out: rules by names, classes and ids, alone or inside each other (`.a > b`), by their weight.
//! What depends on more (the width of the page, `:first-child`, attributes) says nothing here, and text
//! is read when nothing is known.

use std::collections::HashMap;

use cssparser::color::parse_named_color;
use html5ever::Attribute;

use super::frame;
use super::plain::{length, rgb};
use super::value::Style;
use crate::dom::{Node, NodeId, attribute};
use crate::names::is_block;
use crate::plain::is_of_a_table;

/// Text with less contrast than this to what is behind it is not seen: 1 is the same colour. The palest
/// text that people are meant to read has 1.5 and more.
const LEAST_CONTRAST: f64 = 1.1;

/// Text smaller than this, and boxes lower than this, in pixels, show nothing.
const SMALLEST: f64 = 3.0;

/// How many comparisons of an element with a part of a selector are made for one message. No real one
/// comes near.
const MAX_COMPARISONS: usize = 5_000_000;

/// A colour, as far as it is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Paint {
    /// One of ours, a picture, or something half transparent.
    #[default]
    Unknown,
    Solid([u8; 3]),
}

/// How an element takes part in the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Gone,
    Inline,
    /// It has a height and a width of its own.
    Box,
}

/// What a list of declarations says about whether its element is seen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Facts {
    shape: Option<Shape>,
    visible: Option<bool>,
    small: Option<bool>,
    text: Option<Paint>,
    ground: Option<Paint>,
    /// It cuts off what does not fit.
    cuts: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
    max_width: Option<f64>,
    max_height: Option<f64>,
    keeps_lines: Option<bool>,
}

impl Facts {
    fn overridden_by(self, stronger: &Self) -> Self {
        Self {
            shape: stronger.shape.or(self.shape),
            visible: stronger.visible.or(self.visible),
            small: stronger.small.or(self.small),
            text: stronger.text.or(self.text),
            ground: stronger.ground.or(self.ground),
            cuts: stronger.cuts.or(self.cuts),
            width: stronger.width.or(self.width),
            height: stronger.height.or(self.height),
            max_width: stronger.max_width.or(self.max_width),
            max_height: stronger.max_height.or(self.max_height),
            keeps_lines: stronger.keeps_lines.or(self.keeps_lines),
        }
    }

    /// Adds a declaration, `value` as the sanitiser writes it.
    fn add(&mut self, name: &str, value: &str) {
        match name {
            "display" => {
                self.shape = match value {
                    "none" => Some(Shape::Gone),
                    "inline" | "contents" | "initial" => Some(Shape::Inline),
                    "inherit" | "unset" | "revert" | "revert-layer" => return,
                    _ => Some(Shape::Box),
                }
            }
            "visibility" => {
                self.visible = match value {
                    "hidden" | "collapse" => Some(false),
                    "visible" | "initial" => Some(true),
                    _ => return,
                }
            }
            "font-size" => self.small = is_small(value).or(self.small),
            "font" => {
                let size = value.split(' ').find_map(is_small);
                self.small = size.or(self.small);
            }
            "color" => self.text = paint(value).or(self.text),
            "background-color" | "background" => self.ground = ground(value).or(self.ground),
            "background-image" if value != "none" => self.ground = Some(Paint::Unknown),
            "overflow" | "overflow-x" | "overflow-y" => self.cuts = Some(value != "visible"),
            "width" => self.width = length(value),
            "height" => self.height = length(value),
            "max-width" => self.max_width = length(value),
            "max-height" => self.max_height = length(value),
            "white-space" => {
                self.keeps_lines = Some(value.starts_with("pre") || value == "break-spaces");
            }
            _ => {}
        }
    }
}

/// What a style says, and what of it is `!important`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Said {
    plain: Facts,
    important: Facts,
}

impl Said {
    pub(super) fn of(style: &Style) -> Self {
        let mut said = Self::default();
        for (name, whole) in style.declarations() {
            let value = frame::plain(whole);
            let facts = if value.len() < whole.len() {
                &mut said.important
            } else {
                &mut said.plain
            };
            facts.add(name, value);
        }
        said
    }

    fn says_nothing(&self) -> bool {
        *self == Self::default()
    }
}

/// One element in a selector.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Compound {
    /// Its name; `None` for any.
    pub(super) element: Option<String>,
    pub(super) classes: Vec<String>,
    pub(super) ids: Vec<String>,
}

impl Compound {
    fn fits(&self, node: &Node) -> bool {
        let Some(name) = node.html_name() else {
            return false;
        };
        let attrs = node.attrs();
        self.element
            .as_deref()
            .is_none_or(|element| element == name)
            && self.ids.iter().all(|id| attribute(attrs, "id") == Some(id))
            && self.classes.iter().all(|class| {
                attribute(attrs, "class")
                    .is_some_and(|all| all.split_ascii_whitespace().any(|one| one == class))
            })
    }

    /// What an element must have for it, to find the rules for one.
    fn key(&self) -> String {
        match (self.ids.first(), self.classes.first(), &self.element) {
            (Some(id), ..) => format!("#{id}"),
            (_, Some(class), _) => format!(".{class}"),
            (_, _, Some(element)) => element.clone(),
            _ => "*".to_owned(),
        }
    }
}

/// A selector of nothing but names, classes and ids: each element with whether it stands directly in the
/// one before it.
pub(super) type Path = Vec<(bool, Compound)>;

#[derive(Debug)]
struct Rule {
    path: Path,
    weight: (usize, usize, usize),
    said: Said,
}

/// The rules of a message's style sheets that say something about what is seen.
#[derive(Debug, Default)]
pub(crate) struct Rules {
    all: Vec<Rule>,
    /// Their places, in order, by what the last element of their selectors must have.
    by_key: HashMap<String, Vec<usize>>,
    comparisons: usize,
}

impl Rules {
    pub(super) fn add(&mut self, path: Path, said: &Said) {
        let Some((_, last)) = path.last() else {
            return;
        };
        // More elements than bits: nobody writes that.
        if said.says_nothing() || path.len() >= 32 {
            return;
        }
        let sum = |count: fn(&Compound) -> usize| path.iter().map(|(_, one)| count(one)).sum();
        let weight = (
            sum(|one| one.ids.len()),
            sum(|one| one.classes.len()),
            sum(|one| usize::from(one.element.is_some())),
        );
        self.by_key
            .entry(last.key())
            .or_default()
            .push(self.all.len());
        self.all.push(Rule {
            path,
            weight,
            said: *said,
        });
    }

    /// What the rules say about an element, and what they say more strongly than its own style.
    fn of(&mut self, nodes: &[Node], id: NodeId) -> Said {
        let mut said = Said::default();
        if self.all.is_empty() {
            return said;
        }
        let node = &nodes[id];
        let attrs = node.attrs();
        let mut found: Vec<usize> = Vec::new();
        let mut look = |key: &str| found.extend(self.by_key.get(key).into_iter().flatten());
        look("*");
        look(node.html_name().unwrap_or_default());
        if let Some(id) = attribute(attrs, "id") {
            look(&format!("#{id}"));
        }
        let classes = attribute(attrs, "class").unwrap_or("");
        for class in classes.split_ascii_whitespace() {
            look(&format!(".{class}"));
        }
        // The same class can be named twice.
        found.sort_by_key(|at| (self.all[*at].weight, *at));
        found.dedup();
        let mut around: Option<Vec<NodeId>> = None;
        for at in found {
            let rule = &self.all[at];
            let fits = if let [(_, only)] = &*rule.path {
                self.comparisons += 1;
                only.fits(node)
            } else {
                let around = around.get_or_insert_with(|| {
                    let mut all: Vec<NodeId> =
                        std::iter::successors(Some(id), |id| nodes[*id].parent()).collect();
                    all.reverse();
                    all
                });
                self.comparisons += around.len() * rule.path.len();
                self.comparisons <= MAX_COMPARISONS && leads_to(&rule.path, nodes, around)
            };
            if fits && self.comparisons <= MAX_COMPARISONS {
                said.plain = said.plain.overridden_by(&rule.said.plain);
                said.important = said.important.overridden_by(&rule.said.important);
            }
        }
        said
    }
}

/// Whether `path` fits the last of `line`, elements that stand in each other from the outside in.
fn leads_to(path: &Path, nodes: &[Node], line: &[NodeId]) -> bool {
    // A bit for each beginning of the path: whether it ends in the element before, or in any before it.
    let (mut before, mut anywhere) = (0_u32, 0_u32);
    for id in line {
        let mut here = 0;
        for (at, (directly, one)) in path.iter().enumerate() {
            let from = if *directly { before } else { anywhere };
            if (at == 0 || from & (1 << (at - 1)) != 0) && one.fits(&nodes[*id]) {
                here |= 1 << at;
            }
        }
        before = here;
        anywhere |= here;
    }
    before & (1 << (path.len() - 1)) != 0
}

/// What is known of the place in the message that is being read.
#[derive(Clone, Copy, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
pub(crate) struct Sight {
    /// `display: none`, here or around it: it is not even a gap.
    pub(crate) gone: bool,
    invisible: bool,
    small: bool,
    cut_off: bool,
    text: Paint,
    /// `None` on the paper itself.
    ground: Option<Paint>,
    /// The lines of the text are its own.
    pub(crate) keeps_lines: bool,
}

impl Sight {
    /// The same inside an element, whose own style is `style`.
    pub(crate) fn inside(
        self,
        rules: &mut Rules,
        nodes: &[Node],
        id: NodeId,
        style: &Style,
    ) -> Self {
        let node = &nodes[id];
        let name = node.html_name().unwrap_or_default();
        let (sheet, own) = (rules.of(nodes, id), Said::of(style));
        let facts = given(name, node.attrs())
            .overridden_by(&sheet.plain)
            .overridden_by(&own.plain)
            .overridden_by(&sheet.important)
            .overridden_by(&own.important);
        let is_box = !is_of_a_table(name)
            && match facts.shape {
                Some(shape) => shape == Shape::Box,
                None => is_block(name),
            };
        let least = |one: Option<f64>, other: Option<f64>| {
            one.into_iter().chain(other).fold(f64::INFINITY, f64::min)
        };
        let is_closed = least(facts.width, facts.max_width) <= 1.0
            || least(facts.height, facts.max_height) <= SMALLEST;
        Self {
            gone: self.gone || facts.shape == Some(Shape::Gone),
            invisible: facts.visible.map_or(self.invisible, |visible| !visible),
            small: facts.small.unwrap_or(self.small),
            cut_off: self.cut_off || (is_box && facts.cuts == Some(true) && is_closed),
            text: facts.text.unwrap_or(self.text),
            ground: facts.ground.or(self.ground),
            keeps_lines: facts.keeps_lines.unwrap_or(self.keeps_lines),
        }
    }

    /// Whether text here is seen.
    pub(crate) fn is_seen(&self) -> bool {
        let ground = self.ground.unwrap_or(Paint::Solid([255; 3]));
        let same = match (self.text, ground) {
            (Paint::Solid(text), Paint::Solid(ground)) => contrast(text, ground) < LEAST_CONTRAST,
            _ => false,
        };
        !(self.gone || self.invisible || self.small || self.cut_off || same)
    }
}

/// What an element says without a style.
fn given(name: &str, attrs: &[Attribute]) -> Facts {
    let colour = |name| attribute(attrs, name).and_then(old_colour);
    Facts {
        shape: attribute(attrs, "hidden").map(|_| Shape::Gone),
        text: match name {
            // Links have a colour of ours.
            "a" if attribute(attrs, "href").is_some() => Some(Paint::Unknown),
            "font" => colour("color"),
            _ => None,
        },
        ground: match name {
            _ if attribute(attrs, "background").is_some() => Some(Paint::Unknown),
            _ if is_of_a_table(name) => colour("bgcolor"),
            "mark" => Some(Paint::Unknown),
            _ => None,
        },
        keeps_lines: (name == "pre").then_some(true),
        ..Facts::default()
    }
}

/// A colour in an attribute, where the `#` may be missing.
fn old_colour(value: &str) -> Option<Paint> {
    let value = value.trim().to_ascii_lowercase();
    paint(&value)
        .filter(|paint| *paint != Paint::Unknown)
        .or_else(|| {
            let hash = format!("#{value}");
            Some(rgb(&hash).map_or(Paint::Unknown, Paint::Solid))
        })
}

/// `None` when it changes nothing.
fn paint(value: &str) -> Option<Paint> {
    if matches!(value, "inherit" | "unset" | "currentcolor") {
        return None;
    }
    let named = || {
        parse_named_color(value)
            .ok()
            .map(|(red, green, blue)| [red, green, blue])
    };
    Some(
        rgb(value)
            .or_else(named)
            .map_or(Paint::Unknown, Paint::Solid),
    )
}

fn ground(value: &str) -> Option<Paint> {
    if matches!(value, "transparent" | "none" | "initial" | "unset") {
        return None;
    }
    paint(value)
}

/// Whether a font size shows nothing; `None` when it is no size, or one that follows the text around it.
fn is_small(value: &str) -> Option<bool> {
    if let Some(size) = length(value) {
        return Some(size < SMALLEST);
    }
    let is_word = matches!(
        value,
        "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "xxx-large"
    );
    let is_nothing = matches!(value, "0" | "0%" | "0em" | "0rem");
    (is_word || is_nothing).then_some(is_nothing)
}

/// The contrast of WCAG 2.
fn contrast(one: [u8; 3], other: [u8; 3]) -> f64 {
    let light = |colour: [u8; 3]| {
        let [red, green, blue] = colour.map(|part| {
            let part = f64::from(part) / 255.0;
            if part <= 0.040_45 {
                part / 12.92
            } else {
                ((part + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    };
    let (one, other) = (light(one) + 0.05, light(other) + 0.05);
    one.max(other) / one.min(other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_told_apart_as_the_eye_does() {
        assert_eq!(paint("white"), Some(Paint::Solid([255; 3])));
        assert_eq!(
            paint("#FFF".to_ascii_lowercase().as_str()),
            Some(Paint::Solid([255; 3]))
        );
        assert_eq!(paint("rgb(1, 2, 3)"), Some(Paint::Solid([1, 2, 3])));
        assert_eq!(paint("rgba(1, 2, 3, 0.5)"), Some(Paint::Unknown));
        assert_eq!(paint("inherit"), None);
        assert_eq!(ground("transparent"), None);
        assert_eq!(old_colour(" FFFFFF "), Some(Paint::Solid([255; 3])));
        assert_eq!(old_colour("nonsense"), Some(Paint::Unknown));
        assert!((contrast([0; 3], [255; 3]) - 21.0).abs() < 0.01);
        assert!(contrast([254; 3], [255; 3]) < LEAST_CONTRAST);
        assert!(contrast([204; 3], [255; 3]) > LEAST_CONTRAST);
    }

    #[test]
    fn a_path_fits_where_a_browser_says_so() {
        use crate::{parse, policy::Limits, report::LimitsReached};
        let limits = Limits::default();
        let mut work = limits.max_work;
        let html =
            "<div class=a><p class='b x'><i class=c>1</i></p></div><p class=b><i class=c>2</i></p>";
        let nodes = parse::parse(html, &limits, &mut LimitsReached::default(), &mut work)
            .expect("a few elements");
        let lines: Vec<Vec<NodeId>> = (0..nodes.len())
            .filter(|id| nodes[*id].html_name() == Some("i"))
            .map(|id| {
                let mut line: Vec<_> =
                    std::iter::successors(Some(id), |id| nodes[*id].parent()).collect();
                line.reverse();
                line
            })
            .collect();
        let class = |directly, name: &str| {
            (
                directly,
                Compound {
                    classes: vec![name.to_owned()],
                    ..Compound::default()
                },
            )
        };
        for (path, first, second) in [
            (vec![class(false, "c")], true, true),
            (vec![class(false, "b"), class(true, "c")], true, true),
            (vec![class(false, "a"), class(false, "c")], true, false),
            (vec![class(false, "a"), class(true, "c")], false, false),
            (
                vec![class(false, "a"), class(true, "b"), class(true, "c")],
                true,
                false,
            ),
            (vec![class(false, "c"), class(false, "b")], false, false),
            (vec![class(false, "b")], false, false),
        ] {
            assert_eq!(leads_to(&path, &nodes, &lines[0]), first, "{path:?}");
            assert_eq!(leads_to(&path, &nodes, &lines[1]), second, "{path:?}");
        }
    }
}
