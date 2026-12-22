//! A bound on the attributes of one tag, applied before the HTML tokenizer reads them.
//!
//! html5ever compares every new attribute with all earlier ones of the same tag, so one tag of a
//! few megabytes would cost hours. The tokenizer cannot be stopped inside a tag and does not say
//! which state it is in, so [`AttributeGuard`] follows every tag the text *could* contain at once:
//! each `<` that a tag name may follow starts a path through the standard's tag states, and paths
//! in the same state are merged, keeping the larger attribute count. The tag the tokenizer is
//! really in is always one of the paths, so the bound holds whatever the context; the work is a
//! few steps per byte.
//!
//! A path that is not real (a `<` inside a comment, say) could reach the bound by mistake. Two
//! things keep that harmless: paths end as soon as the tokenizer is seen to produce something
//! after they started ([`AttributeGuard::next_chunk`]), and what is cut is only the rest of the
//! tag, up to its `>`.

use crate::dom::MAX_ATTRIBUTES;

/// The states of the HTML standard's tokenizer inside a tag, "in front of a tag" included.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    TagOpen,
    EndTagOpen,
    TagName,
    BeforeName,
    Name,
    AfterName,
    BeforeValue,
    DoubleQuoted,
    SingleQuoted,
    Unquoted,
    AfterQuoted,
    SelfClosing,
}

/// Every state, in the order of its number.
const STATES: [State; 12] = [
    State::TagOpen,
    State::EndTagOpen,
    State::TagName,
    State::BeforeName,
    State::Name,
    State::AfterName,
    State::BeforeValue,
    State::DoubleQuoted,
    State::SingleQuoted,
    State::Unquoted,
    State::AfterQuoted,
    State::SelfClosing,
];

/// For each state, the largest attribute count of a path in it, or `None` when no path is.
type Paths = [Option<usize>; STATES.len()];

const NO_PATHS: Paths = [None; STATES.len()];

/// Where a byte leads from a state, and whether it starts an attribute; `None` ends the path.
fn step(state: State, byte: u8) -> Option<(State, bool)> {
    let space = matches!(byte, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r');
    // What the states between attributes share.
    let between = |on_other: (State, bool)| match byte {
        _ if space => Some((State::BeforeName, false)),
        b'/' => Some((State::SelfClosing, false)),
        b'>' => None,
        _ => Some(on_other),
    };
    match state {
        State::TagOpen if byte == b'/' => Some((State::EndTagOpen, false)),
        State::TagOpen | State::EndTagOpen => byte
            .is_ascii_alphabetic()
            .then_some((State::TagName, false)),
        State::TagName => between((State::TagName, false)),
        State::BeforeName | State::AfterQuoted | State::SelfClosing => between((State::Name, true)),
        State::Name | State::AfterName => match byte {
            _ if space => Some((State::AfterName, false)),
            b'=' => Some((State::BeforeValue, false)),
            _ if state == State::Name => between((State::Name, false)),
            _ => between((State::Name, true)),
        },
        State::BeforeValue => match byte {
            _ if space => Some((State::BeforeValue, false)),
            b'"' => Some((State::DoubleQuoted, false)),
            b'\'' => Some((State::SingleQuoted, false)),
            b'>' => None,
            _ => Some((State::Unquoted, false)),
        },
        State::DoubleQuoted => Some(match byte {
            b'"' => (State::AfterQuoted, false),
            _ => (state, false),
        }),
        State::SingleQuoted => Some(match byte {
            b'\'' => (State::AfterQuoted, false),
            _ => (state, false),
        }),
        State::Unquoted => match byte {
            _ if space => Some((State::BeforeName, false)),
            b'>' => None,
            _ => Some((state, false)),
        },
    }
}

/// See the [module documentation](self).
pub(crate) struct AttributeGuard {
    /// Paths that started before the current chunk.
    old: Paths,
    /// Paths that started in it.
    new: Paths,
}

impl AttributeGuard {
    pub(crate) fn new() -> Self {
        Self {
            old: NO_PATHS,
            new: NO_PATHS,
        }
    }

    /// Reads a chunk and returns where an attribute starts that would be one too many for a tag
    /// that may be open there. The text from there up to the tag's end must not reach the
    /// tokenizer; the guard has forgotten that tag.
    pub(crate) fn read(&mut self, chunk: &str) -> Option<usize> {
        let mut any = self.old.iter().chain(&self.new).any(Option::is_some);
        for (index, byte) in chunk.bytes().enumerate() {
            if any {
                let mut too_many = false;
                for paths in [&mut self.old, &mut self.new] {
                    too_many |= advance(paths, byte);
                }
                if too_many {
                    return Some(index);
                }
            }
            if byte == b'<' {
                self.new[State::TagOpen as usize].get_or_insert(0);
                any = true;
            } else if any && byte == b'>' {
                any = self.old.iter().chain(&self.new).any(Option::is_some);
            }
        }
        None
    }

    /// The chunk was tokenized. When the tokenizer produced a token from it, the tag it is in now
    /// (if any) started in this chunk, so the older paths are not real.
    pub(crate) fn next_chunk(&mut self, produced_token: bool) {
        if produced_token {
            self.old = self.new;
        } else {
            for (old, new) in self.old.iter_mut().zip(self.new) {
                *old = (*old).max(new);
            }
        }
        self.new = NO_PATHS;
    }
}

/// Moves every path over one byte; returns whether one of them passed the bound (and ended it).
fn advance(paths: &mut Paths, byte: u8) -> bool {
    let mut next = NO_PATHS;
    let mut too_many = false;
    for state in STATES {
        let Some(count) = paths[state as usize] else {
            continue;
        };
        if let Some((to, starts_attribute)) = step(state, byte) {
            let count = count + usize::from(starts_attribute);
            if count > MAX_ATTRIBUTES {
                too_many = true;
                continue;
            }
            let slot = &mut next[to as usize];
            *slot = (*slot).max(Some(count));
        }
    }
    *paths = next;
    too_many
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The attribute count of the largest path after `text`.
    fn attributes(text: &str) -> Option<usize> {
        let mut guard = AttributeGuard::new();
        assert_eq!(guard.read(text), None);
        guard.new.iter().copied().max().flatten()
    }

    #[test]
    fn attributes_are_counted_as_the_standard_does() {
        for (text, count) in [
            ("<a", Some(0)),
            ("</a ", Some(0)),
            ("<a b", Some(1)),
            ("<a b c", Some(2)),
            ("<a b = c d", Some(2)),
            ("<a b='c d e' f", Some(2)),
            ("<a b=\"c d e\"f", Some(2)),
            ("<a b=\"c d e", Some(1)),
            ("<a/b/c/=/", Some(3)),
            ("<a =b", Some(1)),
            ("<a b=c/d e", Some(2)),
            ("<a b==c", Some(1)),
            ("<a\tb\nc\x0cd\re", Some(4)),
            ("<a b  =  \"x\" >", None),
            ("<a b='>' c", Some(2)),
            ("<a b=>", None),
            ("<a b=x>", None),
            ("<a b/>", None),
            ("< a b", None),
            ("</ a b", None),
            ("<!a b", None),
            ("a b c", None),
        ] {
            assert_eq!(attributes(text), count, "{text:?}");
        }
    }

    #[test]
    fn the_first_attribute_past_the_bound_is_found() {
        let head = format!("text <a{}", " b".repeat(MAX_ATTRIBUTES));
        let mut guard = AttributeGuard::new();
        assert_eq!(guard.read(&format!("{head} c>")), Some(head.len() + 1));
        // The tag is forgotten: what follows is not found again.
        assert_eq!(guard.read("c d>"), None);
        assert_eq!(AttributeGuard::new().read(&format!("{head}>")), None);
    }

    #[test]
    fn a_tag_is_followed_over_chunks_until_a_token_ends_it() {
        let half = " b".repeat(MAX_ATTRIBUTES / 2 + 1);
        let mut guard = AttributeGuard::new();
        assert_eq!(guard.read(&format!("<a{half}")), None);
        guard.next_chunk(false);
        assert!(guard.read(&half).is_some());

        let mut guard = AttributeGuard::new();
        assert_eq!(guard.read(&format!("<a{half}")), None);
        // The token may come from what stood in front of this tag.
        guard.next_chunk(true);
        assert_eq!(guard.read(""), None);
        guard.next_chunk(true);
        assert_eq!(guard.read(&half), None);
    }
}
