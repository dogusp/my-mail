//! The pieces rich text is made of ([MSFT-RTF], "RTF Syntax").

/// A piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Token<'a> {
    /// `{`
    Open,
    /// `}`
    Close,
    /// `\name` or `\nameN`.
    Word(&'a [u8], Option<i32>),
    /// `\` and a character that is no letter.
    Symbol(u8),
    /// `\'hh`
    Hex(u8),
    /// Text up to the next piece. Line ends are none of it.
    Text(&'a [u8]),
}

/// Takes the pieces off the front of the text.
#[derive(Debug, Clone)]
pub(super) struct Tokens<'a> {
    rest: &'a [u8],
}

impl<'a> Tokens<'a> {
    pub(super) const fn new(text: &'a [u8]) -> Self {
        Self { rest: text }
    }

    /// Leaves out `count` bytes: what stands after `\binN`.
    fn skip(&mut self, count: usize) {
        self.rest = self.rest.get(count..).unwrap_or_default();
    }

    fn control(&mut self) -> Option<Token<'a>> {
        let (first, after) = self.rest.split_first()?;
        if !first.is_ascii_alphabetic() {
            self.rest = after;
            if *first == b'\''
                && let Some(value) = after.get(..2).and_then(hex)
            {
                self.skip(2);
                return Some(Token::Hex(value));
            }
            return Some(Token::Symbol(*first));
        }
        let length = count(self.rest, u8::is_ascii_alphabetic);
        let (name, after) = self.rest.split_at(length);
        let sign = usize::from(after.first() == Some(&b'-'));
        let digits = count(&after[sign..], u8::is_ascii_digit);
        let mut number = None;
        self.rest = after;
        if digits > 0 {
            // More digits than a number has are cut off by the largest one.
            let value = after[sign..sign + digits].iter().fold(0_i32, |sum, digit| {
                sum.saturating_mul(10)
                    .saturating_add(i32::from(digit - b'0'))
            });
            number = Some(if sign == 1 { -value } else { value });
            self.skip(sign + digits);
        }
        // One space belongs to the word.
        if self.rest.first() == Some(&b' ') {
            self.skip(1);
        }
        if name == b"bin" {
            self.skip(
                number
                    .and_then(|count| usize::try_from(count).ok())
                    .unwrap_or(0),
            );
        }
        Some(Token::Word(name, number))
    }
}

fn count(bytes: &[u8], is_part: impl Fn(&u8) -> bool) -> usize {
    bytes
        .iter()
        .position(|byte| !is_part(byte))
        .unwrap_or(bytes.len())
}

fn hex(digits: &[u8]) -> Option<u8> {
    digits.iter().try_fold(0, |value, digit| {
        let digit = u8::try_from(char::from(*digit).to_digit(16)?).ok()?;
        Some(value << 4 | digit)
    })
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let (first, after) = self.rest.split_first()?;
            match first {
                b'{' => {
                    self.rest = after;
                    return Some(Token::Open);
                }
                b'}' => {
                    self.rest = after;
                    return Some(Token::Close);
                }
                b'\\' => {
                    self.rest = after;
                    return self.control();
                }
                b'\r' | b'\n' | 0 => self.rest = after,
                _ => {
                    let length = count(self.rest, |byte| !b"{}\\\r\n\0".contains(byte));
                    let (text, rest) = self.rest.split_at(length);
                    self.rest = rest;
                    return Some(Token::Text(text));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pieces() {
        let all = |text: &'static [u8]| Tokens::new(text).collect::<Vec<_>>();
        assert_eq!(
            all(b"{\\rtf1 a\r\nb\\'e9\\~\\b0c\\u-10 ?}"),
            [
                Token::Open,
                Token::Word(b"rtf", Some(1)),
                Token::Text(b"a"),
                Token::Text(b"b"),
                Token::Hex(0xe9),
                Token::Symbol(b'~'),
                Token::Word(b"b", Some(0)),
                Token::Text(b"c"),
                Token::Word(b"u", Some(-10)),
                Token::Text(b"?"),
                Token::Close,
            ]
        );
        // Bytes that are no text, too many of them, a number that is too large, and nothing.
        assert_eq!(
            all(b"\\bin3 }}}x"),
            [Token::Word(b"bin", Some(3)), Token::Text(b"x")]
        );
        assert_eq!(all(b"\\bin99 x"), [Token::Word(b"bin", Some(99))]);
        assert_eq!(all(b"\\bin-9"), [Token::Word(b"bin", Some(-9))]);
        assert_eq!(all(b"\\f99999999999"), [Token::Word(b"f", Some(i32::MAX))]);
        assert_eq!(all(b"\\'zz"), [Token::Symbol(b'\''), Token::Text(b"zz")]);
        assert_eq!(all(b"\\a-"), [Token::Word(b"a", None), Token::Text(b"-")]);
        assert_eq!(all(b"\\"), []);
    }
}
