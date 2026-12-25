//! What is seen of a message, for its text for a screen reader: what is not on the screen is not read
//! aloud either. Styles are applied here as a browser does, as far as that can be told without laying the
//! message out: rules by names, classes and ids, alone or inside each other (`.a > b`), by their weight.
//! What depends on more (the width of the page, `:first-child`, attributes) hides nothing, and where it may show something, that is
//! shown: text is only taken for unseen when that is certain.
//!
//! What colour lies behind a text is certain as long as the boxes around it have the text in them. Where they may not (it floats out,
//! its box is lower than it is, the colour is that of an inline element or of a column) only a colour that all of them share is; where
//! something may lie over what follows it (a far shadow, a coloured box in one that is too low for it) none is.

use std::collections::HashMap;

use html5ever::Attribute;

use super::frame;
use super::grammar::{self, FontSize, Judged, Length};
use super::value::Style;
use crate::dom::{Node, NodeData, NodeId, attribute};
use crate::found::Found;
use crate::names::{BODY_ELEMENT, allowed_element, is_block};
use crate::plain::is_of_a_table;

/// Text with less contrast than this to what is behind it is not seen: 1 is the same colour. The palest
/// text that people are meant to read has 1.5 and more.
const LEAST_CONTRAST: f64 = 1.1;

/// Text smaller than this, and boxes lower than this, in pixels, show nothing.
const SMALLEST: f64 = 3.0;

/// The size of text when nobody says it, in pixels.
const USUAL_SIZE: f64 = 16.0;

/// Browsers show no smaller text than this when its size is a share of theirs, not a number of pixels.
const SMALLEST_SHARE: f64 = 6.0;

/// What a shadow, an outline or the padding of an inline element may reach beyond it, and by how much its corners may be round,
/// without a letter lying on something else, in pixels.
const NEAR: f64 = 3.0;

/// The widest letter, in sizes of its font.
const WIDEST_LETTER: f64 = 1.2;

/// A box with less than this part of the room around it, and margins of more, make it narrow for words.
const NARROW_SHARE: f64 = 0.5;
const WIDE_MARGIN: f64 = 60.0;

/// A line of less than so many times its text is lower than that.
const LOWEST_LINE: f64 = 0.9;

/// How much a colour covers to count as one that covers all.
const COVERS: f64 = 0.98;

/// What a message is shown on.
const PAPER: Paint = Paint::Solid([255; 3]);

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
    /// That of what is around it.
    Around,
}

/// Whether the text that stands directly in an element is seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    /// It is, or it cannot be told.
    #[default]
    Seen,
    /// It has the colour of what is behind it.
    SameColour,
    /// It is hidden, cut off or too small.
    Hidden,
    /// The message was made so that finding out takes too long.
    TooMuchWork,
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
    font: Option<FontSize>,
    text: Option<Paint>,
    /// Its text has a shadow, which is seen where the text is not.
    shadow: Option<bool>,
    ground: Option<Paint>,
    /// A picture lies on the ground.
    pictured: Option<bool>,
    /// It cuts off what does not fit.
    cuts: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
    max_width: Option<f64>,
    max_height: Option<f64>,
    min_width: Option<f64>,
    min_height: Option<f64>,
    /// It has room around its text, where what does not fit is still seen.
    padded: Option<bool>,
    /// It may take more room than it asks for.
    grows: Option<bool>,
    keeps_lines: Option<bool>,
    /// It has no box of its own to paint.
    boxless: Option<bool>,
    /// Its ground is not behind all of its text: it ends at the text or the letters.
    loose: Option<bool>,
    /// The corners of its ground are round, which text may lie in.
    round: Option<bool>,
    /// Something else is drawn over its ground: a shadow inside it.
    shaded: Option<bool>,
    /// Its shadow or its outline lies over what is around it.
    far: Option<bool>,
    /// It has a padding or a border that would lie over other lines if it stood in one.
    thick: Option<bool>,
    /// It has a border.
    bordered: Option<bool>,
    floats: Option<bool>,
    /// It is not where its box begins, which may be too wide then.
    pushed: Option<bool>,
    /// Its lines may stand outside its box: they are lower than their text, begin elsewhere or never end.
    low_lines: Option<bool>,
    indented: Option<bool>,
    endless: Option<bool>,
    /// It may have less room than its words need, and nobody knows how much.
    squeezed: Option<bool>,
}

impl Facts {
    fn overridden_by(self, stronger: &Self) -> Self {
        Self {
            shape: stronger.shape.or(self.shape),
            visible: stronger.visible.or(self.visible),
            font: stronger.font.or(self.font),
            text: stronger.text.or(self.text),
            shadow: stronger.shadow.or(self.shadow),
            ground: stronger.ground.or(self.ground),
            pictured: stronger.pictured.or(self.pictured),
            cuts: stronger.cuts.or(self.cuts),
            width: stronger.width.or(self.width),
            height: stronger.height.or(self.height),
            max_width: stronger.max_width.or(self.max_width),
            max_height: stronger.max_height.or(self.max_height),
            min_width: stronger.min_width.or(self.min_width),
            min_height: stronger.min_height.or(self.min_height),
            padded: stronger.padded.or(self.padded),
            grows: stronger.grows.or(self.grows),
            keeps_lines: stronger.keeps_lines.or(self.keeps_lines),
            boxless: stronger.boxless.or(self.boxless),
            loose: stronger.loose.or(self.loose),
            round: stronger.round.or(self.round),
            shaded: stronger.shaded.or(self.shaded),
            far: stronger.far.or(self.far),
            thick: stronger.thick.or(self.thick),
            bordered: stronger.bordered.or(self.bordered),
            floats: stronger.floats.or(self.floats),
            pushed: stronger.pushed.or(self.pushed),
            low_lines: stronger.low_lines.or(self.low_lines),
            indented: stronger.indented.or(self.indented),
            endless: stronger.endless.or(self.endless),
            squeezed: stronger.squeezed.or(self.squeezed),
        }
    }

    /// What it paints behind its text; `None` when what is around it shows through.
    fn painted(&self) -> Option<Paint> {
        let is = |flag: Option<bool>| flag == Some(true);
        if is(self.pictured) || is(self.shaded) {
            return Some(Paint::Unknown);
        }
        let paint = self.ground.filter(|paint| *paint != Paint::Around)?;
        Some(if is(self.loose) || is(self.boxless) || is(self.round) {
            Paint::Unknown
        } else {
            paint
        })
    }

    /// How high it is at most, whatever is in it.
    fn low(&self) -> Option<f64> {
        let is_certain = |side: &f64| side.is_finite();
        [self.height, self.max_height]
            .into_iter()
            .flatten()
            .filter(is_certain)
            .reduce(f64::min)
    }

    /// How wide it is at most for its words; `None` when it is as wide as what is around it.
    fn room(&self) -> Option<f64> {
        let widths = [self.width, self.max_width].into_iter().flatten();
        let room = widths.filter(|side| side.is_finite()).reduce(f64::min);
        if self.squeezed == Some(true) || (room.is_some() && self.padded == Some(true)) {
            return Some(0.0);
        }
        room
    }

    fn is_box(&self, name: &str) -> bool {
        match self.shape {
            Some(shape) => shape == Shape::Box,
            None => {
                matches!(name, "body" | BODY_ELEMENT) || (is_block(name) && !is_of_a_table(name))
            }
        }
    }

    /// What of this may show an element that is hidden otherwise. Colours may be any.
    fn doubtful(self) -> Self {
        let long = |length: Option<f64>| length.filter(|length| *length > SMALLEST);
        Self {
            shape: self.shape.filter(|shape| *shape != Shape::Gone),
            visible: self.visible.filter(|visible| *visible),
            font: self.font.filter(|size| match size {
                FontSize::Pixels(size) => *size >= SMALLEST,
                FontSize::Times(times) => *times >= 1.0,
                FontSize::Unknown => true,
            }),
            text: self.text.map(|_| Paint::Unknown),
            shadow: self.shadow.filter(|shadow| *shadow),
            ground: self.ground.map(|_| Paint::Unknown),
            pictured: self.pictured.filter(|pictured| *pictured),
            cuts: self.cuts.filter(|cuts| !cuts),
            width: long(self.width),
            height: long(self.height),
            max_width: long(self.max_width),
            max_height: long(self.max_height),
            min_width: long(self.min_width),
            min_height: long(self.min_height),
            padded: self.padded.filter(|padded| *padded),
            grows: self.grows.filter(|grows| *grows),
            keeps_lines: None,
            boxless: self.boxless.filter(|boxless| *boxless),
            loose: self.loose.filter(|loose| *loose),
            round: self.round.filter(|round| *round),
            shaded: self.shaded.filter(|shaded| *shaded),
            far: self.far.filter(|far| *far),
            thick: self.thick.filter(|thick| *thick),
            bordered: self.bordered.filter(|bordered| *bordered),
            floats: self.floats.filter(|floats| *floats),
            pushed: self.pushed.filter(|pushed| *pushed),
            low_lines: self.low_lines.filter(|low| *low),
            indented: self.indented.filter(|indented| *indented),
            endless: self.endless.filter(|endless| *endless),
            squeezed: self.squeezed.filter(|squeezed| *squeezed),
        }
    }

    /// Adds a declaration, `value` as the sanitiser writes it. One that every browser refuses says nothing; where that is not
    /// certain, it says what shows most.
    fn add(&mut self, name: &str, value: &str) {
        match name {
            "display" => self.display(value),
            // `inherit` too: in what is hidden it is read all the same.
            "visibility" => self.visible = Some(!matches!(value, "hidden" | "collapse")),
            "font-size" => match grammar::font_size(value, USUAL_SIZE) {
                Judged::Is(size) => self.font = Some(size),
                Judged::Wrong => {}
                Judged::Unknown => self.font = Some(FontSize::Unknown),
            },
            "font" => match grammar::font(value, USUAL_SIZE) {
                Judged::Is(Some((size, line))) => {
                    self.font = Some(size);
                    self.low_lines = Some(line.is_some_and(is_low_line));
                }
                Judged::Wrong => {}
                Judged::Is(None) | Judged::Unknown => {
                    self.font = Some(FontSize::Unknown);
                    self.low_lines = Some(true);
                }
            },
            "color" => {
                if let Some(paint) = paint(value) {
                    self.text = Some(paint);
                }
            }
            "text-shadow" => self.shadow = Some(value != "none"),
            "overflow" | "overflow-x" | "overflow-y" => self.cuts = Some(grammar::cuts(value)),
            "float" => self.floats = Some(value != "none"),
            "text-indent" => {
                self.indented = Some(
                    !grammar::length(value)
                        .known()
                        .is_some_and(Length::is_nothing),
                );
            }
            "line-height" => {
                if grammar::line_height(value) != Judged::Wrong {
                    self.low_lines = Some(is_low_line(value));
                }
            }
            "letter-spacing" | "word-spacing" => {
                let near = |length: Length| length.pixels().is_some_and(|length| length <= 1.0);
                if value != "normal" && !grammar::length(value).known().is_some_and(near) {
                    self.squeezed = Some(true);
                }
            }
            "white-space" => {
                self.keeps_lines = Some(value.starts_with("pre") || value == "break-spaces");
                self.endless = Some(!matches!(
                    value,
                    "normal" | "initial" | "pre-wrap" | "pre-line" | "break-spaces"
                ));
            }
            "table-layout" if value != "auto" => self.squeezed = Some(true),
            "flex" | "flex-grow" | "flex-basis" if !matches!(value, "none" | "0") => {
                self.grows = Some(true);
            }
            _ if name.starts_with("background") => self.paint_ground(name, value),
            _ if name.starts_with("border")
                || name.starts_with("outline")
                || name == "box-shadow" =>
            {
                self.draw_around(name, value);
            }
            _ => self.measure(name, value),
        }
    }

    fn display(&mut self, value: &str) {
        self.boxless = Some(false);
        self.shape = Some(match value {
            "none" => Shape::Gone,
            "block" | "inline-block" | "list-item" | "flow-root" => Shape::Box,
            "flex" | "inline-flex" | "grid" | "inline-grid" => {
                self.squeezed = Some(true);
                Shape::Box
            }
            // What is laid out as a table is as large as what is in it.
            "inline" | "initial" | "unset" | "table" | "inline-table" | "table-cell"
            | "table-row" | "table-row-group" | "table-header-group" | "table-footer-group"
            | "table-caption" => Shape::Inline,
            _ => {
                self.boxless = Some(true);
                Shape::Inline
            }
        });
    }

    fn paint_ground(&mut self, name: &str, value: &str) {
        match name {
            "background-color" => {
                if let Some(ground) = ground(value) {
                    self.ground = Some(ground);
                }
            }
            "background-image" => {
                self.pictured = Some(!matches!(value, "none" | "initial" | "unset"));
            }
            "background-clip" => {
                self.loose = Some(!matches!(value, "border-box" | "padding-box" | "initial"));
            }
            "background" => {
                if let Some(found) = grammar::background(value) {
                    self.ground = Some(found.colour.map_or(Paint::Around, laid));
                    self.pictured = Some(found.pictured);
                    self.loose = Some(found.clipped);
                } else {
                    self.ground = Some(Paint::Unknown);
                    self.pictured = Some(true);
                }
            }
            _ => {}
        }
    }

    fn draw_around(&mut self, name: &str, value: &str) {
        if name == "box-shadow" {
            let shadow = grammar::box_shadow(value);
            self.shaded = Some(shadow.is_none_or(|(inside, _)| inside));
            self.far = Some(shadow.is_none_or(|(_, far)| far > NEAR));
        } else if name.contains("radius") {
            if reaches(value) {
                self.round = Some(true);
            }
        } else if name.starts_with("outline") {
            if reaches(value) {
                self.far = Some(true);
            }
        } else if !is_nothing(value) {
            self.bordered = Some(true);
            if reaches(value) {
                self.thick = Some(true);
            }
        }
    }

    /// The sides of the box and the room in and around it.
    fn measure(&mut self, name: &str, value: &str) {
        let side = |known: &mut Option<f64>| match grammar::size(value) {
            Judged::Is(length) => *known = Some(length.pixels().unwrap_or(f64::INFINITY)),
            Judged::Wrong => {}
            Judged::Unknown => *known = Some(f64::INFINITY),
        };
        match name {
            "width" | "max-width" => {
                let is_narrow = match grammar::size(value) {
                    Judged::Is(Length::Share(share)) => share < NARROW_SHARE,
                    Judged::Is(Length::Times(_) | Length::Unsized) => true,
                    Judged::Is(Length::Pixels(_)) | Judged::Wrong => false,
                    Judged::Unknown => {
                        !(matches!(value, "auto" | "none") || grammar::is_wide(value))
                    }
                };
                if is_narrow {
                    self.squeezed = Some(true);
                }
                side(if name == "width" {
                    &mut self.width
                } else {
                    &mut self.max_width
                });
            }
            "height" => side(&mut self.height),
            "max-height" => side(&mut self.max_height),
            "min-width" => side(&mut self.min_width),
            "min-height" => side(&mut self.min_height),
            "padding" => match grammar::sides(value) {
                Judged::Is(sides) => {
                    let [above, _, below, _] = sides;
                    let is_near = |side: Length| side.pixels().is_some_and(|side| side <= NEAR);
                    self.padded = Some(!sides.into_iter().all(Length::is_nothing));
                    self.thick = Some(!(is_near(above) && is_near(below)));
                }
                Judged::Wrong => {}
                Judged::Unknown => {
                    self.padded = Some(true);
                    self.thick = Some(true);
                }
            },
            // Without one side the others may be there.
            "padding-top" | "padding-right" | "padding-bottom" | "padding-left"
                if !grammar::size(value).known().is_some_and(Length::is_nothing) =>
            {
                self.padded = Some(true);
                if matches!(name, "padding-top" | "padding-bottom") && reaches(value) {
                    self.thick = Some(true);
                }
            }
            "margin" | "margin-left" | "margin-right" if is_length(value) => {
                self.pushed = Some(true);
                let is_wide = |part: &str| match grammar::length(part) {
                    Judged::Is(length) => length.pixels().is_none_or(|side| side > WIDE_MARGIN),
                    Judged::Wrong | Judged::Unknown => part != "auto",
                };
                if grammar::parts(value).into_iter().any(is_wide) {
                    self.squeezed = Some(true);
                }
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

    fn doubtful(self) -> Self {
        Self {
            plain: self.plain.doubtful(),
            important: self.important.doubtful(),
        }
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
    /// It is not known whether it applies: it only shows, and wins over those that are known to.
    is_doubtful: bool,
    said: Said,
}

/// The rules of a message's style sheets that say something about what is seen.
#[derive(Debug, Default)]
pub(crate) struct Rules {
    all: Vec<Rule>,
    /// Their places, in order, by what the last element of their selectors must have.
    by_key: HashMap<String, Vec<usize>>,
    comparisons: usize,
    /// What was found, by the place of what is around an element and its name, id and classes. No selector here asks for more, so
    /// the thousandth cell of a table costs what the first did.
    known: HashMap<(usize, String), (usize, Said)>,
    /// Rules that some screens follow may apply.
    pub(super) minds_screens: bool,
    /// Something may lie over what follows it, so no ground is certain. See [`Rules::look_over`].
    may_cover: bool,
    /// Something in the message has another ground than the paper: a text that leaves its box may stand on it.
    has_grounds: bool,
    /// The longest word of the message, in letters: a box that is too narrow for it does not hold it.
    longest_word: usize,
}

/// A place while a message is looked over.
#[derive(Clone, Copy, Default)]
struct Outline {
    place: usize,
    /// How high the box is at most in which it stands.
    low: Option<f64>,
}

impl Rules {
    pub(super) fn new(minds_screens: bool) -> Self {
        Self {
            minds_screens,
            ..Self::default()
        }
    }

    /// A rule for some of the elements with these names.
    pub(super) fn add_doubtful(&mut self, last: Compound, said: &Said) {
        self.push(vec![(false, last)], &said.doubtful(), true);
    }

    pub(super) fn add(&mut self, path: Path, said: &Said) {
        // More elements than bits: nobody writes that.
        if path.len() >= 32 {
            if let Some((_, last)) = path.into_iter().next_back() {
                self.add_doubtful(last, said);
            }
            return;
        }
        self.push(path, said, false);
    }

    fn push(&mut self, path: Path, said: &Said, is_doubtful: bool) {
        let Some((_, last)) = path.last().filter(|_| !said.says_nothing()) else {
            return;
        };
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
            is_doubtful,
            said: *said,
        });
    }

    /// Looks for what may lie over what follows it: boxes stand in their places and nothing is laid over them on purpose (there is no
    /// `position`), but a box that has less room than what is in it is run over. `reads` is how much of styles may be read for it.
    pub(crate) fn look_over(&mut self, nodes: &[Node], root: NodeId, mut reads: usize) {
        self.may_cover = false;
        self.has_grounds = false;
        self.longest_word = 0;
        let mut word = 0;
        let mut left: Vec<(NodeId, Outline)> = vec![(root, Outline::default())];
        while let Some((id, around)) = left.pop() {
            if id != root {
                left.extend(nodes[id].next.map(|next| (next, around)));
            }
            let mut inside = around;
            if let NodeData::Text(text) = &nodes[id].data {
                for letter in text.chars() {
                    word = if letter.is_whitespace() && letter != '\u{a0}' {
                        0
                    } else {
                        word + 1
                    };
                    self.longest_word = self.longest_word.max(word);
                }
            }
            // What is not kept is passed over; its content stays.
            if let Some(name) = nodes[id].html_name()
                && (id == root || allowed_element(name).is_some())
            {
                let attrs = nodes[id].attrs();
                let css = attribute(attrs, "style").unwrap_or_default();
                let Some(rest) = reads.checked_sub(css.len()) else {
                    self.may_cover = true;
                    return;
                };
                reads = rest;
                let own = Said::of(&Style::of_attribute(css, &mut Found::default()));
                let (place, facts) = self.facts(nodes, id, around.place, &own);
                inside.place = place;
                if facts.shape == Some(Shape::Gone) {
                    continue;
                }
                self.has_grounds |= facts.painted().is_some_and(|paint| paint != PAPER)
                    || (facts.bordered == Some(true) && facts.thick == Some(true));
                if name == "br" || facts.is_box(name) || is_of_a_table(name) {
                    word = 0;
                }
                if covers(name, attrs, &facts, around.low) {
                    self.may_cover = true;
                    return;
                }
                if facts.cuts == Some(true) {
                    inside.low = None;
                } else if facts.is_box(name) && facts.low().is_some() {
                    inside.low = facts.low();
                } else if facts.low_lines == Some(true) {
                    inside.low = Some(0.0);
                }
            }
            left.extend(nodes[id].first_child.map(|child| (child, inside)));
        }
    }

    /// All that is said about an element whose own style says `own`, and its place.
    fn facts(&mut self, nodes: &[Node], id: NodeId, place: usize, own: &Said) -> (usize, Facts) {
        let node = &nodes[id];
        let (place, sheet) = self.of(nodes, id, place);
        let facts = given(node.html_name().unwrap_or_default(), node.attrs())
            .overridden_by(&sheet.plain)
            .overridden_by(&own.plain)
            .overridden_by(&sheet.important)
            .overridden_by(&own.important);
        (place, facts)
    }

    /// Whether a column of a table may have a colour, which lies behind its cells.
    fn paints_columns(&mut self, nodes: &[Node], table: NodeId, place: usize) -> bool {
        let children = |id: NodeId| {
            std::iter::successors(nodes[id].first_child, |id| nodes[*id].next)
                .filter(|id| matches!(nodes[*id].html_name(), Some("col" | "colgroup")))
        };
        children(table).any(|group| {
            std::iter::once(group).chain(children(group)).any(|column| {
                let attrs = nodes[column].attrs();
                attribute(attrs, "bgcolor").is_some()
                    || attribute(attrs, "style")
                        .is_some_and(|css| css.to_ascii_lowercase().contains("background"))
                    || self
                        .facts(nodes, column, place, &Said::default())
                        .1
                        .painted()
                        .is_some()
            })
        })
    }

    /// What the rules say about an element, and what they say more strongly than its own style.
    ///
    /// `place` is that of the element around it; its own is returned.
    fn of(&mut self, nodes: &[Node], id: NodeId, place: usize) -> (usize, Said) {
        if self.all.is_empty() {
            return (0, Said::default());
        }
        let node = &nodes[id];
        let of = |name| attribute(node.attrs(), name).unwrap_or_default();
        let name = node.html_name().unwrap_or_default();
        let key = (place, format!("{name}\0{}\0{}", of("id"), of("class")));
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        // The one around everything is 0.
        let found = (self.known.len() + 1, self.find(nodes, id));
        self.known.insert(key, found);
        found
    }

    fn find(&mut self, nodes: &[Node], id: NodeId) -> Said {
        let mut said = Said::default();
        if self.comparisons > MAX_COMPARISONS {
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
        // Putting them in order costs as well.
        self.comparisons += found.len();
        // The same class can be named twice.
        found.sort_by_key(|at| (self.all[*at].is_doubtful, self.all[*at].weight, *at));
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
    /// The size of the text in pixels, when it was said; endless when nobody knows.
    font: Option<f64>,
    /// A number of pixels was said for it, or for what it is a share of.
    is_absolute: bool,
    cut_off: bool,
    /// Not all rules were looked at.
    unsure: bool,
    /// See [`Rules::of`].
    place: usize,
    text: Paint,
    shadow: bool,
    /// `None` on the paper itself.
    ground: Option<Paint>,
    /// Not all that lies behind it, down to the paper, has this one colour.
    is_mixed: bool,
    /// The ground is that of an inline element: blocks in it do not have it.
    is_inline_ground: bool,
    /// See [`Facts`].
    low_lines: bool,
    indented: bool,
    endless: bool,
    /// How wide the narrowest box around it is, when one is narrow.
    room: Option<f64>,
    /// See [`Rules::look_over`].
    may_be_covered: bool,
    has_grounds: bool,
    longest_word: usize,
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
        let (place, facts) = rules.facts(nodes, id, self.place, &Said::of(style));
        let is_box = !is_of_a_table(name) && facts.is_box(name);
        let least = |one: Option<f64>, other: Option<f64>| {
            one.into_iter().chain(other).fold(f64::INFINITY, f64::min)
        };
        let is_long = |length: Option<f64>, least| length.is_some_and(|length| length > least);
        let is_closed = facts.padded != Some(true)
            && facts.grows != Some(true)
            && ((least(facts.width, facts.max_width) <= 1.0 && !is_long(facts.min_width, 1.0))
                || (least(facts.height, facts.max_height) <= SMALLEST
                    && !is_long(facts.min_height, SMALLEST)));
        let font = match facts.font {
            None => self.font,
            Some(FontSize::Pixels(size)) => Some(size),
            Some(FontSize::Times(times)) if times <= 0.0 => Some(0.0),
            Some(FontSize::Times(times)) => Some(self.font.unwrap_or(USUAL_SIZE) * times),
            Some(FontSize::Unknown) => Some(f64::INFINITY),
        };
        let has_columns = name == "table" && rules.paints_columns(nodes, id, place);
        let ground = self.ground_inside(name, node.attrs(), &facts, has_columns, rules.has_grounds);
        Self {
            gone: self.gone || facts.shape == Some(Shape::Gone),
            invisible: facts.visible.map_or(self.invisible, |visible| !visible),
            font,
            is_absolute: self.is_absolute || matches!(facts.font, Some(FontSize::Pixels(_))),
            place,
            unsure: self.unsure || rules.comparisons > MAX_COMPARISONS,
            cut_off: self.cut_off || (is_box && facts.cuts == Some(true) && is_closed),
            text: match facts.text {
                None | Some(Paint::Around) => self.text,
                Some(paint) => paint,
            },
            shadow: facts.shadow.unwrap_or(self.shadow),
            may_be_covered: rules.may_cover,
            has_grounds: rules.has_grounds,
            longest_word: rules.longest_word,
            room: self.room.into_iter().chain(facts.room()).reduce(f64::min),
            keeps_lines: facts.keeps_lines.unwrap_or(self.keeps_lines),
            ..ground
        }
    }

    /// This, with what lies behind the text in an element.
    fn ground_inside(
        self,
        name: &str,
        attrs: &[Attribute],
        facts: &Facts,
        has_columns: bool,
        has_grounds: bool,
    ) -> Self {
        let is = |flag: Option<bool>| flag == Some(true);
        let is_of_a_table = is_of_a_table(name);
        // A row that is laid out as text has no ground behind its cells.
        let is_apart = (is_of_a_table && facts.shape != Some(Shape::Inline)) || facts.is_box(name);
        let around = self.ground.unwrap_or(PAPER);
        // It may stand outside the boxes around it.
        let floats = is(facts.floats)
            || (matches!(name, "table" | "img")
                && attribute(attrs, "align").is_some_and(|side| {
                    ["left", "right"]
                        .iter()
                        .any(|one| side.trim().eq_ignore_ascii_case(one))
                }));
        let is_wide = (facts.width.is_some() || facts.min_width.is_some())
            && (is(facts.pushed) || is(facts.padded) || is_long_side(facts));
        let leaves = floats || is_wide || name == "caption" || (self.is_inline_ground && is_apart);
        let behind = if leaves && (self.is_mixed || has_grounds) {
            Paint::Unknown
        } else {
            around
        };
        let painted = if has_columns {
            Some(Paint::Unknown)
        } else if facts.visible.map_or(self.invisible, |visible| !visible) {
            // It paints nothing itself, though what is in it may be visible.
            facts.painted().map(|_| Paint::Unknown)
        } else {
            facts.painted()
        };
        let is_mixed = self.is_mixed || painted.is_some_and(|paint| paint != around);
        let low_lines = facts.low_lines.unwrap_or(self.low_lines);
        let indented = facts.indented.unwrap_or(self.indented);
        let endless = facts.endless.unwrap_or(self.endless);
        // The text may stand outside its own box.
        let sticks_out =
            low_lines || indented || endless || (facts.is_box(name) && facts.low().is_some());
        let ground = if sticks_out && (is_mixed || has_grounds) {
            Paint::Unknown
        } else {
            painted.unwrap_or(behind)
        };
        Self {
            ground: Some(ground),
            is_mixed,
            is_inline_ground: if painted.is_some() {
                !is_apart
            } else {
                self.is_inline_ground && !is_apart
            },
            low_lines,
            indented,
            endless,
            ..self
        }
    }

    /// The same for a picture, which has neither a size of text nor its colour. `is_tiny`: too small to show anything.
    pub(crate) fn shown_as_picture(&self, is_tiny: bool) -> Shown {
        if self.unsure {
            Shown::TooMuchWork
        } else if is_tiny || self.gone || self.invisible || self.cut_off {
            Shown::Hidden
        } else {
            Shown::Seen
        }
    }

    /// Whether text here is seen.
    pub(crate) fn is_seen(&self) -> bool {
        !self.is_hidden() && !self.has_same_colour()
    }

    /// The same with the reason.
    pub(crate) fn shown(&self) -> Shown {
        if self.unsure {
            // Also of what seems hidden: a rule that was not looked at may show it.
            Shown::TooMuchWork
        } else if self.is_hidden() {
            Shown::Hidden
        } else if self.has_same_colour() {
            Shown::SameColour
        } else {
            Shown::Seen
        }
    }

    fn is_hidden(&self) -> bool {
        let is_small = self.font.is_some_and(|size| {
            let shown = if self.is_absolute || size <= 0.0 {
                size
            } else {
                size.max(SMALLEST_SHARE)
            };
            shown < SMALLEST
        });
        self.gone || self.invisible || is_small || self.cut_off
    }

    /// Whether a word may stand outside the box around it, on another ground.
    fn runs_out(&self) -> bool {
        #[allow(clippy::cast_precision_loss)] // Never that long.
        let longest = self.longest_word as f64 * self.font.unwrap_or(USUAL_SIZE) * WIDEST_LETTER;
        (self.is_mixed || self.has_grounds) && self.room.is_some_and(|room| longest > room)
    }

    fn has_same_colour(&self) -> bool {
        let ground = self.ground.unwrap_or(PAPER);
        !self.shadow
            && !self.may_be_covered
            && !self.runs_out()
            && match (self.text, ground) {
                (Paint::Solid(text), Paint::Solid(ground)) => {
                    contrast(text, ground) < LEAST_CONTRAST
                }
                _ => false,
            }
    }
}

/// What an element says without a style.
fn given(name: &str, attrs: &[Attribute]) -> Facts {
    let colour = |name| attribute(attrs, name).map(old_colour);
    Facts {
        shape: attribute(attrs, "hidden").map(|_| Shape::Gone),
        text: match name {
            // Links have a colour of ours.
            "a" if attribute(attrs, "href").is_some() => Some(Paint::Unknown),
            "font" => colour("color").filter(|paint| *paint != Paint::Around),
            // The browser's own, as its ground.
            "mark" => Some(Paint::Unknown),
            _ => None,
        },
        ground: match name {
            _ if attribute(attrs, "background").is_some() => Some(Paint::Unknown),
            _ if is_of_a_table(name) => colour("bgcolor"),
            "mark" => Some(Paint::Unknown),
            _ => None,
        },
        font: match name {
            // A size of its own, whatever is around it.
            "font" if attribute(attrs, "size").is_some() => Some(FontSize::Unknown),
            "big" => Some(FontSize::Times(1.2)),
            "h1" => Some(FontSize::Times(2.0)),
            "h2" => Some(FontSize::Times(1.5)),
            "h3" => Some(FontSize::Times(1.17)),
            _ => None,
        },
        keeps_lines: (name == "pre").then_some(true),
        ..Facts::default()
    }
}

/// A colour in an attribute: a name, `#rgb`, or six digits, where the `#` may be missing. Of anything else browsers make a colour
/// too, though not the one that seems to be meant (`fff` is nearly black).
fn old_colour(value: &str) -> Paint {
    let value = value.trim().to_ascii_lowercase();
    let is_bare = value.len() == 6 && value.bytes().all(|b| b.is_ascii_hexdigit());
    let is_known = is_bare
        || matches!((value.starts_with('#'), value.len()), (true, 4 | 7))
        || value.bytes().all(|b| b.is_ascii_alphabetic());
    let hash = if is_bare { "#" } else { "" };
    match grammar::colour(&format!("{hash}{value}")) {
        Judged::Is((colour, covers)) if is_known && covers >= COVERS => Paint::Solid(colour),
        _ => Paint::Unknown,
    }
}

/// Whether an element may lie over what follows the box it stands in, which is `low` at most, or over other lines.
fn covers(name: &str, attrs: &[Attribute], facts: &Facts, low: Option<f64>) -> bool {
    let is = |flag: Option<bool>| flag == Some(true);
    let is_painted = facts.painted().is_some() || is(facts.bordered);
    if is(facts.far) || ((is(facts.loose) || is(facts.boxless)) && facts.ground.is_some()) {
        return true;
    }
    if !facts.is_box(name) && !is_of_a_table(name) && is(facts.thick) && is_painted {
        return true;
    }
    let Some(low) = low else {
        return false;
    };
    if name == "img" {
        let given = attribute(attrs, "height").and_then(|height| height.trim().parse().ok());
        return facts.low().or(given).is_none_or(|height| height > low);
    }
    is_painted || name == "hr"
}

/// Whether a length in a value is long, or not known.
fn reaches(value: &str) -> bool {
    grammar::parts(value).into_iter().any(|part| {
        let is_number =
            part.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'));
        let is_worked_out = ["calc(", "min(", "max(", "clamp("]
            .into_iter()
            .any(|function| part.starts_with(function));
        is_worked_out
            || part == "thick"
            || (is_number
                && !grammar::length(part.trim_end_matches(','))
                    .known()
                    .and_then(Length::pixels)
                    .is_some_and(|length| length.abs() <= NEAR))
    })
}

/// Whether there is a length in it that is not nothing; `auto` is none.
fn is_length(value: &str) -> bool {
    grammar::parts(value).into_iter().any(|part| {
        part.contains(|c: char| c.is_ascii_digit())
            && !grammar::length(part)
                .known()
                .is_some_and(Length::is_nothing)
    })
}

/// Whether a width is a part of what is around it that may be more than all of it.
fn is_long_side(facts: &Facts) -> bool {
    [facts.width, facts.min_width]
        .into_iter()
        .flatten()
        .any(f64::is_finite)
}

fn is_low_line(value: &str) -> bool {
    match grammar::line_height(value) {
        Judged::Is(Some(times)) => times < LOWEST_LINE,
        // In pixels it may be less than the text is large.
        _ => true,
    }
}

/// The colour of a text; `None` when the declaration says nothing.
fn paint(value: &str) -> Option<Paint> {
    if matches!(value, "inherit" | "unset" | "currentcolor") {
        return Some(Paint::Around);
    }
    match grammar::colour(value) {
        Judged::Is((colour, covers)) if covers >= COVERS => Some(Paint::Solid(colour)),
        Judged::Is(_) | Judged::Unknown => Some(Paint::Unknown),
        Judged::Wrong => None,
    }
}

/// The colour of a ground; `None` when the declaration says nothing.
fn ground(value: &str) -> Option<Paint> {
    if matches!(value, "initial" | "unset") {
        return Some(Paint::Around);
    }
    match grammar::colour(value) {
        Judged::Is(colour) => Some(laid(colour)),
        // `currentcolor` and `inherit` too: they are not what is around.
        Judged::Unknown => Some(Paint::Unknown),
        Judged::Wrong => None,
    }
}

/// What a colour is on a ground.
fn laid((colour, covers): ([u8; 3], f64)) -> Paint {
    if covers <= 0.0 {
        Paint::Around
    } else if covers >= COVERS {
        Paint::Solid(colour)
    } else {
        Paint::Unknown
    }
}

/// Whether a border is none.
fn is_nothing(value: &str) -> bool {
    grammar::parts(value).into_iter().all(|part| {
        matches!(part, "none" | "hidden")
            || grammar::length(part)
                .known()
                .is_some_and(Length::is_nothing)
    })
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
        assert_eq!(paint("rgb(1, 2, 3)"), Some(Paint::Solid([1, 2, 3])));
        assert_eq!(paint("rgba(1, 2, 3, 0.5)"), Some(Paint::Unknown));
        assert_eq!(paint("inherit"), Some(Paint::Around));
        assert_eq!(paint("#fff bogus"), None);
        assert_eq!(ground("rgba(1, 2, 3, 0)"), Some(Paint::Around));
        assert_eq!(ground("transparent"), Some(Paint::Around));
        assert_eq!(ground("currentcolor"), Some(Paint::Unknown));
        assert_eq!(old_colour(" FFFFFF "), Paint::Solid([255; 3]));
        assert_eq!(old_colour("#FFF"), Paint::Solid([255; 3]));
        for value in [
            "nonsense",
            "fff",
            "rgb(255,255,255)",
            "#ffff",
            "transparent",
        ] {
            assert_eq!(old_colour(value), Paint::Unknown, "{value}");
        }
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
