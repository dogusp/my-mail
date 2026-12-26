//! Lists of addresses (RFC 5322, 3.4), and what programs write in their place.
//!
//! Who a message says it is from decides whether it is trusted, so an address is read whole: a comment,
//! a space or a line break in it does not end it, and a control character in it stays visible as a gap
//! instead of hiding what follows.

use std::ops::Range;

use my_mail_model::{ClaimedAddress, DisplayName, Mailbox};

use super::unfold;
use super::word::{Word, decode_words};

/// The most addresses, and the most groups, read of one field.
pub(crate) const MAX_ADDRESSES: usize = 10_000;
/// The longest encoded word taken as one whatever is in it. RFC 2047 allows 75.
const MAX_WORD: usize = 256;

/// The people a header names, in order, as it claims them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Addresses {
    /// Everybody, those in groups included.
    pub mailboxes: Vec<Mailbox>,
    /// The named groups (`Undisclosed recipients:;`), which may be empty.
    pub groups: Vec<AddressGroup>,
}

/// A named group in a header.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddressGroup {
    /// Its name.
    pub name: DisplayName,
    /// Which of [`Addresses::mailboxes`] are in it.
    pub members: Range<usize>,
}

/// A word, or an `@`.
struct Piece {
    text: String,
    kind: Kind,
    /// Whether white space or a comment comes before it.
    is_apart: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Word,
    Quoted,
    At,
}

impl Addresses {
    /// Adds what a field holds.
    pub(crate) fn read(&mut self, field: &str) {
        let field = unfold(field);
        let mut reader = Reader {
            all: self,
            pieces: Vec::new(),
            has_at: false,
            is_apart: false,
            before_angle: None,
            comment: None,
            follows_address: false,
            group: None,
        };
        reader.read(&field);
    }
}

struct Reader<'a> {
    all: &'a mut Addresses,
    /// The words of the entry so far, or since its `<`.
    pieces: Vec<Piece>,
    /// Whether an `@` is one of them, so that nobody has to look through them for every `:`.
    has_at: bool,
    is_apart: bool,
    /// The words before the `<`, once there was one.
    before_angle: Option<Vec<Piece>>,
    /// The last comment of the entry, where old programs put the name, and how many words came before
    /// it.
    comment: Option<(String, usize)>,
    /// Whether an address in `<>` was just read. What stands between it and the next comma belongs to
    /// nobody, unless it is another address.
    follows_address: bool,
    /// The name of the group that is open, and where it begins.
    group: Option<(DisplayName, usize)>,
}

impl Reader<'_> {
    fn read(&mut self, text: &str) {
        // Once one of them has no end, none after it has: they are characters like others.
        let (mut has_quotes, mut has_comments) = (true, true);
        let mut in_angle = false;
        let mut in_literal = false;
        let mut rest = text;
        while let Some(character) = rest.chars().next() {
            let after = &rest[character.len_utf8()..];
            let is_plain = in_literal && !matches!(character, ']' | ' ' | '\t' | '<' | '>');
            if is_plain {
                self.character(character);
                rest = after;
                continue;
            }
            in_literal = character == '[';
            match character {
                ' ' | '\t' => self.is_apart = true,
                '"' if has_quotes => {
                    if let Some((quoted, after)) = quoted(after) {
                        self.piece(quoted, Kind::Quoted);
                        rest = after;
                        continue;
                    }
                    has_quotes = false;
                }
                '(' if has_comments => {
                    if let Some((comment, after)) = comment(after) {
                        self.comment = Some((comment, self.pieces.len()));
                        self.is_apart = true;
                        rest = after;
                        continue;
                    }
                    has_comments = false;
                }
                '<' => {
                    if in_angle {
                        // The one before has no end.
                        self.end();
                    }
                    self.before_angle = Some(self.take_pieces());
                    in_angle = true;
                }
                '>' if in_angle => {
                    in_angle = false;
                    self.end();
                    self.is_apart = false;
                    self.follows_address = true;
                }
                '"' | '>' => {}
                // A route, which nobody uses any more: `<@a,@b:c@d>`.
                ',' if in_angle && self.pieces.first().is_some_and(|p| p.kind == Kind::At) => {
                    self.character(',');
                }
                ',' | ';' => {
                    in_angle = false;
                    self.end();
                    if character == ';' {
                        self.end_group();
                    }
                }
                ':' if !in_angle && self.is_group_name() => self.start_group(),
                '@' => self.piece("@".to_owned(), Kind::At),
                '=' if after.starts_with('?') => {
                    let length = encoded_word(rest);
                    if length > 0 {
                        // Whatever is in it, such as a comma, it is one word.
                        self.piece(rest[..length].to_owned(), Kind::Word);
                        rest = &rest[length..];
                        continue;
                    }
                    self.character(character);
                }
                _ => self.character(character),
            }
            rest = after;
        }
        self.end();
        self.end_group();
    }

    /// Adds to the word that is being read, or begins one.
    fn character(&mut self, character: char) {
        match self.pieces.last_mut() {
            Some(last) if last.kind == Kind::Word && !self.is_apart => last.text.push(character),
            _ => self.piece(character.to_string(), Kind::Word),
        }
    }

    fn piece(&mut self, text: String, kind: Kind) {
        self.has_at |= kind == Kind::At;
        self.pieces.push(Piece {
            text,
            kind,
            is_apart: std::mem::take(&mut self.is_apart),
        });
    }

    fn is_group_name(&self) -> bool {
        self.group.is_none()
            && self.before_angle.is_none()
            && !self.pieces.is_empty()
            && !self.has_at
    }

    /// The words so far, which are no longer being read.
    fn take_pieces(&mut self) -> Vec<Piece> {
        self.has_at = false;
        std::mem::take(&mut self.pieces)
    }

    fn start_group(&mut self) {
        let name = DisplayName::new(&phrase(&self.take_pieces()));
        self.comment = None;
        self.group = Some((name, self.all.mailboxes.len()));
    }

    fn end_group(&mut self) {
        if let Some((name, start)) = self.group.take()
            && self.all.groups.len() < MAX_ADDRESSES
        {
            self.all.groups.push(AddressGroup {
                name,
                members: start..self.all.mailboxes.len(),
            });
        }
    }

    /// The entry is over.
    fn end(&mut self) {
        let has_at = self.has_at;
        let pieces = self.take_pieces();
        // One in the middle of an address is not its name.
        let comment = self
            .comment
            .take()
            .filter(|(_, at)| *at == 0 || *at == pieces.len())
            .map(|(comment, _)| comment)
            .unwrap_or_default();
        let is_address = self.before_angle.is_some() || has_at;
        if std::mem::take(&mut self.follows_address) && !is_address {
            return;
        }
        let (name, address) = if let Some(before) = self.before_angle.take() {
            (phrase(&before), in_angles(&pieces))
        } else if let Some(at) = pieces.iter().rposition(|piece| piece.kind == Kind::At) {
            let (start, end) = around(&pieces, at);
            let name = if start > 0 {
                phrase(&pieces[..start])
            } else {
                phrase(&pieces[end..])
            };
            (name, join(&pieces[start..end]))
        } else {
            // A name alone.
            (phrase(&pieces), String::new())
        };
        let name = if name.trim().is_empty() {
            decode_words(&comment)
        } else {
            name
        };
        let mailbox = Mailbox {
            name: DisplayName::new(&name),
            address: ClaimedAddress::new(&address),
        };
        let says_something = !mailbox.name.is_empty() || !mailbox.address.is_empty();
        if says_something && self.all.mailboxes.len() < MAX_ADDRESSES {
            self.all.mailboxes.push(mailbox);
        }
    }
}

/// The length of the encoded word `text` begins with, 0 when it begins with none.
fn encoded_word(text: &str) -> usize {
    let start = &text[..text.floor_char_boundary(MAX_WORD)];
    let end = start.find([' ', '\t']).unwrap_or(start.len());
    Word::at_start(&start[..end]).map_or(0, |word| word.length)
}

/// A quoted string from after its first quote: its text, and what follows it. `None` without a last
/// quote.
fn quoted(text: &str) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return Some((out, &text[at + 1..])),
            '\\' => out.extend(characters.next().map(|(_, next)| next)),
            _ => out.push(character),
        }
    }
    None
}

/// A comment from after its parenthesis: its text, and what follows it. `None` without an end.
fn comment(text: &str) -> Option<(String, &str)> {
    let mut depth = 1_usize;
    let mut out = String::new();
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '\\' => {
                out.extend(characters.next().map(|(_, next)| next));
                continue;
            }
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some((out, &text[at + 1..]));
        }
        out.push(character);
    }
    None
}

/// The words of a name.
fn phrase(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for piece in pieces {
        if piece.is_apart && !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&piece.text);
    }
    decode_words(&out)
}

/// Whether nothing is between two pieces of an address: around a dot and an `@`, spaces and comments are
/// allowed and mean nothing.
fn belong_together(before: &Piece, after: &Piece) -> bool {
    let is_joint = |piece: &Piece, dot: bool| piece.kind == Kind::At || dot;
    !after.is_apart
        || is_joint(before, before.text.ends_with('.'))
        || is_joint(after, after.text.starts_with('.'))
}

/// The pieces of the address whose `@` is at `at`.
fn around(pieces: &[Piece], at: usize) -> (usize, usize) {
    let mut start = at;
    while start > 0 && belong_together(&pieces[start - 1], &pieces[start]) {
        start -= 1;
    }
    let mut end = at + 1;
    while end < pieces.len() && belong_together(&pieces[end - 1], &pieces[end]) {
        end += 1;
    }
    (start, end)
}

/// An address as text.
fn join(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for (index, piece) in pieces.iter().enumerate() {
        if let Some(before) = index.checked_sub(1).and_then(|before| pieces.get(before))
            && !belong_together(before, piece)
        {
            out.push(' ');
        }
        if piece.kind == Kind::Quoted {
            out.push('"');
            for character in piece.text.chars() {
                if matches!(character, '"' | '\\') {
                    out.push('\\');
                }
                out.push(character);
            }
            out.push('"');
        } else {
            out.push_str(&piece.text);
        }
    }
    out
}

/// The address between `<` and `>`.
fn in_angles(pieces: &[Piece]) -> String {
    let text = join(pieces);
    if text.starts_with('@')
        && let Some((_, address)) = text.rsplit_once(':')
    {
        return address.to_owned();
    }
    match text.split_at_checked(7) {
        Some((scheme, address)) if scheme.eq_ignore_ascii_case("mailto:") => address.to_owned(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn read(field: &str) -> Addresses {
        let mut all = Addresses::default();
        all.read(field);
        all
    }

    fn pairs(field: &str) -> Vec<(String, String)> {
        read(field)
            .mailboxes
            .iter()
            .map(|one| (one.name.to_string(), one.address.to_string()))
            .collect()
    }

    #[test]
    fn one_address_is_read_in_every_form() {
        for (field, name, address) in [
            ("mara@example.com", "", "mara@example.com"),
            (" <mara@example.com>\r\n", "", "mara@example.com"),
            (
                "Mara Weber <mara@example.com>",
                "Mara Weber",
                "mara@example.com",
            ),
            (
                "\"Weber, Mara\" <mara@example.com>",
                "Weber, Mara",
                "mara@example.com",
            ),
            (
                "\"a \\\"b\\\"\" <m@example.com>",
                "a \"b\"",
                "m@example.com",
            ),
            ("J. R. Doe <j@example.com>", "J. R. Doe", "j@example.com"),
            (
                "mara@example.com (Mara Weber)",
                "Mara Weber",
                "mara@example.com",
            ),
            (
                "Mara\r\n Weber\r\n <mara@example.com>",
                "Mara Weber",
                "mara@example.com",
            ),
            (
                "=?utf-8?Q?J=C3=B6rg?= <j@example.com>",
                "Jörg",
                "j@example.com",
            ),
            (
                "\"=?utf-8?Q?J=C3=B6rg?=\" <j@example.com>",
                "Jörg",
                "j@example.com",
            ),
            (
                "=?utf-8?B?SsO2?= =?utf-8?B?cmc=?= <j@example.com>",
                "Jörg",
                "j@example.com",
            ),
            // Characters in an encoded word that mean something outside.
            (
                "=?utf-8?Q?Doe,_J._<x>?= <j@example.com>",
                "Doe, J. <x>",
                "j@example.com",
            ),
            ("Jörg <j@bücher.example>", "Jörg", "j@bücher.example"),
            (
                "\"john smith\"@example.com",
                "",
                "\"john smith\"@example.com",
            ),
            ("x@[192.0.2.1]", "", "x@[192.0.2.1]"),
            ("x@[IPv6:2001:db8::1]", "", "x@[IPv6:2001:db8::1]"),
            // Obsolete.
            ("<@a.example,@b.example:c@example.com>", "", "c@example.com"),
            ("john . doe @ example . com", "", "john.doe@example.com"),
            // Not right, and seen.
            ("Mara mara@example.com", "Mara", "mara@example.com"),
            ("mara@example.com Mara", "Mara", "mara@example.com"),
            ("Mara <mara@example.com", "Mara", "mara@example.com"),
            ("Mara <mailto:mara@example.com>", "Mara", "mara@example.com"),
            ("\"Mara <mara@example.com>", "Mara", "mara@example.com"),
            ("Mara :) (x <mara@example.com>", ") x", "mara@example.com"),
            ("Mara", "Mara", ""),
            ("Mara <>", "Mara", ""),
        ] {
            let one = pairs(field);
            assert_eq!(one, [(name.to_owned(), address.to_owned())], "{field}");
        }
    }

    #[test]
    fn an_address_cannot_hide_a_part_of_itself() {
        for (field, address) in [
            ("victim@(x)bank.example", "victim@bank.example"),
            ("victim@bank.co(x).uk", "victim@bank.co.uk"),
            ("victim@bank.co\r\n .uk", "victim@bank.co.uk"),
            (
                "victim@bank.example\r@attacker.example",
                "victim@bank.example @attacker.example",
            ),
            (
                "<victim@bank.example\0@attacker.example>",
                "victim@bank.example @attacker.example",
            ),
            (
                "<a@bank.example b@attacker.example>",
                "a@bank.example b@attacker.example",
            ),
        ] {
            assert_eq!(
                pairs(field),
                [(String::new(), address.to_owned())],
                "{field:?}"
            );
        }
        // The other address is the name, which `Mailbox::label` does not show.
        assert_eq!(
            pairs("ceo@bank.example <x@attacker.example>"),
            [(
                "ceo@bank.example".to_owned(),
                "x@attacker.example".to_owned()
            )]
        );
    }

    #[test]
    fn the_last_address_is_the_one() {
        // Two without a comma: mail goes to the last, and the first is only a name.
        assert_eq!(
            pairs("boss@bank.example evil@attacker.example"),
            [(
                "boss@bank.example".to_owned(),
                "evil@attacker.example".to_owned()
            )]
        );
    }

    #[test]
    fn what_never_ends_is_looked_for_once() {
        // Looking for every end anew takes minutes, so the test does not wait for that.
        let (done, is_done) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for text in ["(", "\"", "\"\\", "<", "(a "] {
                let _ = read(&text.repeat(300_000));
            }
            // No group's name, which every one of the colons asks about.
            let _ = read(&format!("{}@{}", "a ".repeat(300_000), ":".repeat(300_000)));
            done.send(()).unwrap();
        });
        let limit = std::time::Duration::from_secs(20);
        assert!(is_done.recv_timeout(limit).is_ok(), "it takes too long");
    }

    #[test]
    fn what_follows_an_address_is_nobody() {
        let a = (String::new(), "a@x".to_owned());
        let b = (String::new(), "b@y".to_owned());
        for field in [
            "<a@x> (Boss), b@y",
            "<a@x> Boss, <b@y>",
            "<a@x> <b@y>",
            "<a@x> b@y",
            "<a@x>;b@y",
        ] {
            assert_eq!(pairs(field), [a.clone(), b.clone()], "{field}");
        }
        assert_eq!(
            pairs("<a@x> B <b@y>")[1],
            ("B".to_owned(), "b@y".to_owned())
        );
        assert_eq!(pairs("<a@x> Boss"), [a]);
    }

    #[test]
    fn lists_and_groups_are_read() {
        let addresses = |field| {
            pairs(field)
                .into_iter()
                .map(|(_, address)| address)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            addresses("a@x.example, , B <b@x.example>; c@x.example,"),
            ["a@x.example", "b@x.example", "c@x.example"]
        );
        // One without its end does not take the next with it.
        assert_eq!(
            addresses("A <a@x.example, B <b@x.example>"),
            ["a@x.example", "b@x.example"]
        );
        assert_eq!(
            addresses("A <a@x.example <b@x.example>"),
            ["a@x.example", "b@x.example"]
        );

        let all = read("Undisclosed recipients:;");
        assert_eq!(all.mailboxes.len(), 0);
        assert_eq!(all.groups[0].name.as_str(), "Undisclosed recipients");
        let all =
            read("z@x.example, Team: A <a@x.example>, b@x.example; c@x.example, Open: d@x.example");
        assert_eq!(all.mailboxes.len(), 5);
        assert_eq!(all.groups[0].members, 1..3);
        assert_eq!(all.groups[1].members, 4..5);
        assert!(read("<>, (x), \"\"").mailboxes.len() <= 1);
        assert_eq!(read(""), Addresses::default());
    }

    #[test]
    fn a_list_has_an_end() {
        assert_eq!(read(&"a,".repeat(20_000)).mailboxes.len(), MAX_ADDRESSES);
        assert_eq!(read(&"a:;".repeat(20_000)).groups.len(), MAX_ADDRESSES);
    }

    proptest! {
        #[test]
        fn anything_is_read(field in "([a@.<>,;:()\"\\\\ \\[\\]]|=\\?utf-8\\?q\\?|\\?=){0,40}") {
            let _ = read(&field);
        }

        #[test]
        fn what_compose_writes_is_read(name in "[a-zA-Zé,.\"\\\\@<>() -]{0,20}", local in "[a-z]{1,8}") {
            let address = format!("{local}@example.com").parse().unwrap();
            let one = my_mail_compose::Recipient::new(&name, address);
            let expected = (one.name().to_string(), one.address().to_string());
            prop_assert_eq!(pairs(&one.to_string()), [expected]);
        }
    }
}
