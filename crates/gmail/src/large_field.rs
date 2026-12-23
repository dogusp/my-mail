//! One long base64url value taken out of a JSON answer while it arrives.
//!
//! Gmail gives a file or a whole message as text inside JSON (`{"size": 9, "data": "…"}`): read the
//! ordinary way, a message of 150 MB would be in memory three times. [`LargeField`] looks at the
//! bytes as they come, decodes the one value on the way and keeps the rest of the JSON, with an
//! empty text in the place of the value, for serde to read.
//!
//! It is a parser of untrusted input: it never panics, the rest is limited, and what serde then
//! refuses is refused. Fuzzed by `fuzz/fuzz_targets/large_field.rs`.

/// The most JSON kept beside the value.
const MAX_REST_BYTES: usize = 1024 * 1024;
/// The longest name of a field looked at.
const MAX_NAME_BYTES: usize = 32;

/// Where in the JSON the reader is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Between values.
    Outside,
    /// In a text that is kept; `name` when it is the name of a field of the outermost object.
    Text { name: bool },
    /// After a backslash in such a text.
    Escaped { name: bool },
    /// In the value that is decoded.
    Value,
    /// After a backslash in the value.
    ValueEscape,
    /// In the four digits of `\uXXXX` in the value: how many came, and their number.
    ValueUnicode(u8, u32),
}

/// Takes the value of `name` out of the outermost object.
pub(crate) struct LargeField {
    name: &'static str,
    place: Place,
    depth: usize,
    /// The next text in the outermost object is the name of a field.
    before_name: bool,
    last_name: Vec<u8>,
    found: bool,
    rest: Vec<u8>,
    /// Six bits a character, until there are bytes of them.
    bits: u32,
    held: u8,
    padding: u8,
    length: u64,
}

impl LargeField {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            place: Place::Outside,
            depth: 0,
            before_name: false,
            last_name: Vec::new(),
            found: false,
            rest: Vec::new(),
            bits: 0,
            held: 0,
            padding: 0,
            length: 0,
        }
    }

    /// How many bytes the value has given so far.
    pub(crate) fn length(&self) -> u64 {
        self.length
    }

    /// Reads the next bytes of the answer; what they give of the value is added to `out`.
    pub(crate) fn read(&mut self, bytes: &[u8], out: &mut Vec<u8>) -> Result<(), &'static str> {
        let before = out.len();
        for byte in bytes {
            self.step(*byte, out)?;
        }
        self.length += u64::try_from(out.len() - before).unwrap_or(u64::MAX);
        Ok(())
    }

    fn keep(&mut self, byte: u8) -> Result<(), &'static str> {
        if self.rest.len() >= MAX_REST_BYTES {
            return Err("the answer is too large");
        }
        self.rest.push(byte);
        Ok(())
    }

    fn step(&mut self, byte: u8, out: &mut Vec<u8>) -> Result<(), &'static str> {
        match self.place {
            Place::Value => match byte {
                b'"' => {
                    self.place = Place::Outside;
                    self.keep(b'"')
                }
                b'\\' => {
                    self.place = Place::ValueEscape;
                    Ok(())
                }
                _ => self.digit(byte, out),
            },
            Place::ValueEscape => match byte {
                // A `/` and a `=` may be written as escapes, and nothing else base64 has.
                b'/' => {
                    self.place = Place::Value;
                    self.digit(b'/', out)
                }
                b'u' => {
                    self.place = Place::ValueUnicode(0, 0);
                    Ok(())
                }
                _ => Err(NOT_BASE64),
            },
            Place::ValueUnicode(count, number) => {
                let digit = char::from(byte).to_digit(16).ok_or(NOT_BASE64)?;
                let number = number * 16 + digit;
                if count < 3 {
                    self.place = Place::ValueUnicode(count + 1, number);
                    return Ok(());
                }
                self.place = Place::Value;
                self.digit(u8::try_from(number).map_err(|_| NOT_BASE64)?, out)
            }
            Place::Escaped { name } => {
                self.place = Place::Text { name };
                if name {
                    self.name_byte(b'\\');
                }
                self.keep(byte)
            }
            Place::Text { name } => {
                match byte {
                    b'\\' => self.place = Place::Escaped { name },
                    b'"' => self.place = Place::Outside,
                    _ if name => self.name_byte(byte),
                    _ => {}
                }
                self.keep(byte)
            }
            Place::Outside => self.outside(byte),
        }
    }

    fn outside(&mut self, byte: u8) -> Result<(), &'static str> {
        match byte {
            b'{' | b'[' => {
                self.depth += 1;
                if self.depth == 1 {
                    self.before_name = byte == b'{';
                }
            }
            b'}' | b']' => self.depth = self.depth.saturating_sub(1),
            b',' if self.depth == 1 => {
                self.before_name = true;
                self.last_name.clear();
            }
            b':' if self.depth == 1 => self.before_name = false,
            b'"' if self.depth == 1 && self.before_name => {
                self.last_name.clear();
                self.place = Place::Text { name: true };
            }
            b'"' if self.depth == 1 && self.last_name == self.name.as_bytes() => {
                if self.found {
                    return Err("the answer has the content twice");
                }
                self.found = true;
                self.place = Place::Value;
            }
            b'"' => self.place = Place::Text { name: false },
            _ => {}
        }
        self.keep(byte)
    }

    fn name_byte(&mut self, byte: u8) {
        // A longer name is not the one looked for, however it goes on.
        if self.last_name.len() <= MAX_NAME_BYTES {
            self.last_name.push(byte);
        }
    }

    /// One character of base64 in either alphabet, with or without padding.
    fn digit(&mut self, byte: u8, out: &mut Vec<u8>) -> Result<(), &'static str> {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' if self.held > 0 && self.padding < 2 => {
                self.padding += 1;
                return Ok(());
            }
            _ => return Err(NOT_BASE64),
        };
        if self.padding > 0 {
            return Err(NOT_BASE64);
        }
        self.bits = (self.bits << 6) | u32::from(value);
        self.held += 6;
        if self.held >= 8 {
            self.held -= 8;
            let [.., byte] = (self.bits >> self.held).to_be_bytes();
            out.push(byte);
            self.bits &= (1 << self.held) - 1;
        }
        Ok(())
    }

    /// The rest of the JSON, once everything was read, and whether the value was in it.
    pub(crate) fn finish(self) -> Result<(serde_json::Value, bool), &'static str> {
        // One character alone gives no byte.
        if self.held >= 6 {
            return Err(NOT_BASE64);
        }
        serde_json::from_slice(&self.rest)
            .map(|rest| (rest, self.found))
            .map_err(|_| "the answer is not JSON")
    }
}

const NOT_BASE64: &str = "the content in the answer is not base64url";

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE, URL_SAFE_NO_PAD};
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::*;

    fn read(json: &str, piece: usize) -> Result<(Value, bool, Vec<u8>), &'static str> {
        let mut field = LargeField::new("data");
        let mut out = Vec::new();
        for bytes in json.as_bytes().chunks(piece.max(1)) {
            field.read(bytes, &mut out)?;
        }
        assert_eq!(field.length(), out.len() as u64);
        let (rest, found) = field.finish()?;
        Ok((rest, found, out))
    }

    #[test]
    fn the_value_is_decoded_and_the_rest_is_kept() {
        let (rest, found, out) = read(
            r#"{ "attachmentId": "a\"data\":", "x": {"data": "no", "y": ["data"]}, "data" : "SGk_-w==", "size": 4 }"#,
            3,
        )
        .unwrap();
        assert!(found);
        assert_eq!(out, b"Hi?\xfb");
        assert_eq!(rest["size"], 4);
        assert_eq!(rest["attachmentId"], "a\"data\":");
        assert_eq!(rest["x"]["data"], "no");
        assert_eq!(rest["data"], "");
    }

    #[test]
    fn escapes_that_json_allows_are_read() {
        let (_, _, out) = read(r#"{"data":"Pz8\/\u0050w\u003D\u003d"}"#, 1).unwrap();
        assert_eq!(out, STANDARD.decode("Pz8/Pw==").unwrap());
    }

    #[test]
    fn an_answer_without_the_value_says_so() {
        for json in [r#"{"size":0}"#, r#"{"data":null}"#, r#"["data","x"]"#, "7"] {
            let (_, found, out) = read(json, 2).unwrap();
            assert!(!found && out.is_empty(), "{json}");
        }
        let (rest, found, out) = read(r#"{"data":""}"#, 2).unwrap();
        assert!(found && out.is_empty());
        assert_eq!(rest, json!({"data": ""}));
    }

    #[test]
    fn what_is_not_right_is_refused() {
        for json in [
            r#"{"data":"a b"}"#,
            r#"{"data":"A"}"#,
            r#"{"data":"AAAAA"}"#,
            r#"{"data":"AA=A"}"#,
            r#"{"data":"AA==="}"#,
            r#"{"data":"="}"#,
            r#"{"data":"\n"}"#,
            r#"{"data":"\u12"}"#,
            r#"{"data":"\uffff"}"#,
            r#"{"data":"AAAA","data":"AAAA"}"#,
            r#"{"data":"AAAA""#,
            r#"{"data":"AAAA"#,
            "",
            "{",
        ] {
            assert!(read(json, 4).is_err(), "{json}");
        }
        let long = format!(r#"{{"x":"{}"}}"#, "x".repeat(MAX_REST_BYTES));
        assert_eq!(read(&long, 4096).unwrap_err(), "the answer is too large");
    }

    proptest! {
        #[test]
        fn it_reads_what_serde_and_base64_read(
            content in prop::collection::vec(any::<u8>(), 0..200),
            before in "\\PC{0,20}",
            after in prop::collection::vec("\\PC{0,8}", 0..4),
            piece in 1usize..64,
            padded in any::<bool>(),
            pretty in any::<bool>(),
        ) {
            let data = if padded { URL_SAFE.encode(&content) } else { URL_SAFE_NO_PAD.encode(&content) };
            let whole = json!({"before": before, "data": data, "nested": {"data": after}});
            let text = if pretty { serde_json::to_string_pretty(&whole).unwrap() } else { whole.to_string() };
            let (rest, found, out) = read(&text, piece).unwrap();
            prop_assert!(found);
            prop_assert_eq!(out, content);
            let mut expected = whole;
            expected["data"] = json!("");
            prop_assert_eq!(rest, expected);
        }

        #[test]
        fn no_bytes_make_it_panic(bytes in prop::collection::vec(any::<u8>(), 0..300), piece in 1usize..9) {
            let mut field = LargeField::new("data");
            let mut out = Vec::new();
            for piece in bytes.chunks(piece) {
                if field.read(piece, &mut out).is_err() {
                    return Ok(());
                }
            }
            let _ = field.finish();
        }
    }
}
