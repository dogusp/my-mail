//! Taking the text out of rich text ([MS-OXRTFEX] 2.2).

use std::collections::HashMap;
use std::fmt::Write as _;

use super::token::{Token, Tokens};
use crate::text::decode;

/// How deep groups can be in each other. Word stops far earlier.
const MAX_DEPTH: usize = 1000;
/// How many fonts are remembered.
const MAX_FONTS: usize = 4096;
/// Within how many pieces the text has to say what it was (2.2.3.1).
const WITHIN: usize = 10;

/// What the rich text was made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// HTML, which is in it.
    Html,
    /// Plain text.
    Plain,
    /// Nothing else: it was written as rich text.
    Rich,
}

/// What came out of it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Text {
    pub(crate) kind: Kind,
    /// HTML, or plain text.
    pub(crate) content: String,
    /// Whether it looks like more than plain text: something is bold, a list, a picture.
    pub(crate) has_look: bool,
}

impl std::fmt::Debug for Text {
    /// Without the text.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "Text({:?}, {} bytes)",
            self.kind,
            self.content.len()
        )
    }
}

/// Parts of the file that are no text of it.
const HIDDEN: &[&[u8]] = &[
    b"annotation",
    b"author",
    b"colortbl",
    b"comment",
    b"filetbl",
    b"footer",
    b"footerf",
    b"footerl",
    b"footerr",
    b"header",
    b"headerf",
    b"headerl",
    b"headerr",
    b"info",
    b"objdata",
    b"pict",
    b"private",
    b"stylesheet",
    b"title",
];

/// Words that make text look like more than it says. The font, its size and the space around it are not among them: all rich
/// text has those.
const LOOKS: &[&[u8]] = &[
    b"b",
    b"field",
    b"highlight",
    b"i",
    b"listtext",
    b"object",
    b"pict",
    b"pntext",
    b"strike",
    b"striked",
    b"trowd",
    b"ul",
    b"uld",
    b"uldb",
    b"ulw",
];

/// What holds inside a group, and is over at its end.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "each is a switch of its own")]
struct State {
    /// Nothing here is shown.
    is_hidden: bool,
    /// Here the fonts are described.
    is_font_table: bool,
    /// Inside `{\*\htmltag …}`: the original itself.
    is_tag: bool,
    /// `\htmlrtf`: what stands in for the original.
    is_substitute: bool,
    font: i32,
    /// How many characters stand in for a `\uN`.
    substitutes: u32,
}

/// A code page by the number of a character set (`\fcharsetN`).
const fn code_page_of(charset: i32) -> Option<u32> {
    Some(match charset {
        0 => 1252,
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        254 => 437,
        255 => 850,
        _ => return None,
    })
}

/// The text so far, and what is not decoded yet.
#[derive(Debug)]
struct Output {
    text: String,
    bytes: Vec<u8>,
    code_page: u32,
    /// The first half of a character that `\uN` writes in two.
    high: Option<u16>,
}

impl Output {
    fn flush(&mut self) {
        if !self.bytes.is_empty() {
            self.text
                .push_str(&decode(&self.bytes, Some(self.code_page)));
            self.bytes.clear();
        }
        if self.high.take().is_some() {
            self.text.push(char::REPLACEMENT_CHARACTER);
        }
    }

    fn bytes(&mut self, bytes: &[u8], code_page: u32) {
        if self.high.is_some() || self.code_page != code_page {
            self.flush();
        }
        self.code_page = code_page;
        self.bytes.extend_from_slice(bytes);
    }

    fn text(&mut self, text: &str) {
        self.flush();
        self.text.push_str(text);
    }

    /// One unit of UTF-16.
    fn unit(&mut self, unit: u16, is_html: bool) {
        let high = self.high.take();
        if (0xd800..0xdc00).contains(&unit) {
            self.high = high;
            self.flush();
            self.high = Some(unit);
            return;
        }
        for found in char::decode_utf16(high.into_iter().chain([unit])) {
            let found = found.unwrap_or(char::REPLACEMENT_CHARACTER);
            self.flush();
            if is_html {
                // Writing to a text cannot fail.
                let _ = write!(self.text, "&#x{:X};", u32::from(found));
            } else {
                self.text.push(found);
            }
        }
    }
}

/// A word that stands for a character: what it is in HTML and in text.
const fn character(word: &[u8]) -> Option<(&'static str, &'static str)> {
    Some(match word {
        b"lquote" => ("&lsquo;", "\u{2018}"),
        b"rquote" => ("&rsquo;", "\u{2019}"),
        b"ldblquote" => ("&ldquo;", "\u{201c}"),
        b"rdblquote" => ("&rdquo;", "\u{201d}"),
        b"bullet" => ("&bull;", "\u{2022}"),
        b"endash" => ("&ndash;", "\u{2013}"),
        b"emdash" => ("&mdash;", "\u{2014}"),
        b"tab" | b"cell" | b"nestcell" => ("\t", "\t"),
        b"par" | b"line" | b"sect" | b"page" | b"row" | b"nestrow" => ("\r\n", "\r\n"),
        _ => return None,
    })
}

/// What the text says it was.
fn kind_of(rtf: &[u8]) -> Kind {
    for token in Tokens::new(rtf).take(WITHIN) {
        match token {
            Token::Word(b"fromhtml", Some(1)) => return Kind::Html,
            Token::Word(b"fromtext", _) => return Kind::Plain,
            Token::Open | Token::Word(..) => {}
            _ => break,
        }
    }
    Kind::Rich
}

/// Reads rich text; `None` when it is none.
pub(crate) fn read(rtf: &[u8]) -> Option<Text> {
    if !rtf.starts_with(b"{\\rtf") {
        return None;
    }
    let kind = kind_of(rtf);
    let mut reader = Reader {
        kind,
        code_page: 1252,
        fonts: HashMap::new(),
        states: Vec::new(),
        too_deep: 0,
        state: State {
            is_hidden: false,
            is_font_table: false,
            is_tag: false,
            is_substitute: false,
            font: -1,
            substitutes: 1,
        },
        described: 0,
        is_starred: false,
        left_out: 0,
        has_look: false,
        output: Output {
            text: String::new(),
            bytes: Vec::new(),
            code_page: 1252,
            high: None,
        },
    };
    for token in Tokens::new(rtf) {
        if !reader.take(token) {
            break;
        }
    }
    reader.output.flush();
    Some(Text {
        kind,
        content: reader.output.text,
        has_look: reader.has_look,
    })
}

struct Reader {
    kind: Kind,
    /// The one of the whole text.
    code_page: u32,
    fonts: HashMap<i32, u32>,
    states: Vec<State>,
    /// How many groups are open that are too deep to be remembered.
    too_deep: usize,
    state: State,
    /// The font the table is describing.
    described: i32,
    /// `\*` came: the next word begins a part that can be left out.
    is_starred: bool,
    /// How many characters still stand in for a `\uN`.
    left_out: u32,
    has_look: bool,
    output: Output,
}

impl Reader {
    const fn is_shown(&self) -> bool {
        !self.state.is_hidden
            && !self.state.is_font_table
            && (self.state.is_tag || !self.state.is_substitute)
    }

    /// The code page of the text here: that of the font, but that of the file inside the original.
    fn current_page(&self) -> u32 {
        if self.state.is_tag {
            self.code_page
        } else {
            let font = self.fonts.get(&self.state.font);
            font.copied().unwrap_or(self.code_page)
        }
    }

    /// Leaves out one of the characters that stand in for a `\uN`.
    const fn is_left_out(&mut self) -> bool {
        let is_left_out = self.left_out > 0;
        self.left_out = self.left_out.saturating_sub(1);
        is_left_out
    }

    fn show(&mut self, html: &str, plain: &str) {
        if self.is_shown() {
            self.output
                .text(if self.kind == Kind::Html { html } else { plain });
        }
    }

    /// Takes one piece; `false` after the last group.
    fn take(&mut self, token: Token<'_>) -> bool {
        match token {
            Token::Open => {
                self.left_out = 0;
                if self.states.len() < MAX_DEPTH {
                    self.states.push(self.state);
                } else {
                    self.too_deep += 1;
                }
            }
            Token::Close => {
                self.left_out = 0;
                if self.too_deep > 0 {
                    self.too_deep -= 1;
                } else if let Some(state) = self.states.pop() {
                    self.state = state;
                }
                return !self.states.is_empty();
            }
            Token::Text(mut text) => {
                while self.left_out > 0 && !text.is_empty() {
                    self.left_out -= 1;
                    text = &text[1..];
                }
                if self.is_shown() && !text.is_empty() {
                    self.output.bytes(text, self.current_page());
                }
            }
            Token::Hex(byte) => {
                if !self.is_left_out() && self.is_shown() {
                    self.output.bytes(&[byte], self.current_page());
                }
            }
            Token::Symbol(b'*') => {
                self.is_starred = true;
                return true;
            }
            Token::Symbol(symbol) => {
                if !self.is_left_out() {
                    self.symbol(symbol);
                }
            }
            Token::Word(word, number) => {
                if !self.is_left_out() {
                    self.word(word, number);
                }
            }
        }
        self.is_starred = false;
        true
    }

    fn symbol(&mut self, symbol: u8) {
        match symbol {
            b'{' | b'}' | b'\\' if self.is_shown() => {
                self.output.bytes(&[symbol], self.current_page());
            }
            b'~' => self.show("&nbsp;", "\u{a0}"),
            b'_' if self.kind == Kind::Html => self.show("&shy;", ""),
            // A hyphen that does not break.
            b'_' => self.show("", "\u{2011}"),
            // The end of a line, as `\par`.
            b'\r' | b'\n' => self.show("\r\n", "\r\n"),
            _ => {}
        }
    }

    fn word(&mut self, word: &[u8], number: Option<i32>) {
        if self.is_starred {
            match word {
                b"htmltag" => {
                    self.state.is_tag = true;
                    return;
                }
                // Of two versions of the same, this is the one in Unicode.
                b"ud" => self.state.is_hidden = false,
                _ => self.state.is_hidden = true,
            }
        }
        self.has_look |= self.is_shown() && number != Some(0) && LOOKS.contains(&word);
        match word {
            b"ansi" => self.code_page = 1252,
            b"mac" => self.code_page = 10000,
            b"pc" => self.code_page = 437,
            b"pca" => self.code_page = 850,
            b"ansicpg" => {
                if let Some(page) = number.and_then(|page| u32::try_from(page).ok())
                    && page != 0
                {
                    self.code_page = page;
                }
            }
            b"fonttbl" => self.state.is_font_table = true,
            b"f" if self.state.is_font_table => self.described = number.unwrap_or_default(),
            // Also where it stands in for the original.
            b"f" => self.state.font = number.unwrap_or_default(),
            b"plain" => self.state.font = -1,
            b"fcharset" => {
                if let Some(page) = number.and_then(code_page_of) {
                    self.describe(page);
                }
            }
            b"cpg" if self.state.is_font_table => {
                if let Some(page) = number.and_then(|page| u32::try_from(page).ok()) {
                    self.describe(page);
                }
            }
            b"htmlrtf" => self.state.is_substitute = number != Some(0),
            b"uc" => self.state.substitutes = number.unwrap_or(1).clamp(0, 100).unsigned_abs(),
            b"u" => {
                if self.is_shown() {
                    // A number of 16 bits, that writers give with or without a sign.
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "the lower half is the unit"
                    )]
                    let unit = number.unwrap_or_default().cast_unsigned() as u16;
                    self.output.unit(unit, self.kind == Kind::Html);
                }
                self.left_out = self.state.substitutes;
            }
            // Text that is there twice, first without Unicode.
            b"upr" => self.state.is_hidden = true,
            _ if HIDDEN.contains(&word) => self.state.is_hidden = true,
            _ => {
                if let Some((html, plain)) = character(word) {
                    self.show(html, plain);
                }
            }
        }
    }

    fn describe(&mut self, page: u32) {
        if self.fonts.len() < MAX_FONTS {
            self.fonts.insert(self.described, page);
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn html(rtf: &str) -> String {
        let text =
            read(format!("{{\\rtf1\\ansi\\ansicpg1252\\fromhtml1 {rtf}}}").as_bytes()).unwrap();
        assert_eq!(text.kind, Kind::Html);
        text.content
    }

    fn rich(rtf: &str) -> String {
        let text = read(format!("{{\\rtf1\\ansi {rtf}}}").as_bytes()).unwrap();
        assert_eq!(text.kind, Kind::Rich);
        text.content
    }

    #[test]
    fn what_has_a_look() {
        for (rtf, has_look) in [
            (
                r"{\fonttbl{\f0 Arial;}}{\stylesheet{\b\i Title;}}\f0\fs20\cf1\ql Text\par",
                false,
            ),
            (r"{\*\generator \b x;}Text\b0  here\i0", false),
            (r"Text \b here\b0 .", true),
            (r"{\pict\wmetafile8 00}", true),
            (r"{\field{\*\fldinst HYPERLINK}{\fldrslt here}}", true),
            (r"{\pntext\bullet\tab}One", true),
        ] {
            let text = read(format!("{{\\rtf1\\ansi {rtf}}}").as_bytes()).unwrap();
            assert_eq!(text.has_look, has_look, "{rtf}");
        }
    }

    #[test]
    fn the_example_of_the_document() {
        // [MS-OXRTFEX] 3.1, shortened.
        let rtf = r#"{\rtf1\ansi\ansicpg1251\fromhtml1 \deff0
{\fonttbl {\f0\fmodern Courier New;}{\f1\fswiss Arial;}{\f2\fswiss\fcharset0 Arial;}}
{\colortbl\red0\green0\blue0;\red0\green0\blue255;}
{\*\htmltag64}
\uc1\pard\plain\deftab360 \f0\fs24
{\*\htmltag <HTML><head>\par
p.MsoNormal, li.MsoNormal \{font-family:Arial;\}\par
\tab <!-- a comment -->\par
<p\par
class="MsoNormal">}
{\htmlrtf \f1 \htmlrtf0 Note the line break inside a P tag. {\*\htmltag <b>}{\htmlrtf \b
\htmlrtf0 This is a bold text{\*\htmltag </b>}} \htmlrtf\par\htmlrtf0}
\htmlrtf \par \htmlrtf0
{\*\htmltag </p>\par
}
{\htmlrtf \f1 \htmlrtf0 References: {\*\htmltag &nbsp;}\htmlrtf \'a0\htmlrtf0 {\*\htmltag
&uml;}\htmlrtf {\f2\'a8}\htmlrtf0{\*\htmltag <br>\par}\htmlrtf\line\htmlrtf0
\{\}\\{\*\htmltag
<br>\par}\htmlrtf\line\htmlrtf0\htmlrtf\par\htmlrtf0}
{\*\htmltag </HTML>\par}}"#;
        let text = read(rtf.as_bytes()).unwrap();
        assert_eq!(text.kind, Kind::Html);
        assert_eq!(
            text.content,
            "<HTML><head>\r\np.MsoNormal, li.MsoNormal {font-family:Arial;}\r\n\t<!-- a comment -->\r\n\
             <p\r\nclass=\"MsoNormal\">Note the line break inside a P tag. <b>This is a bold text</b> \
             </p>\r\nReferences: &nbsp;&uml;<br>\r\n{}\\<br>\r\n</HTML>\r\n"
        );
    }

    #[test]
    fn every_character_set_has_its_code_page() {
        for (charset, byte, letter) in [
            (0, "80", "€"),
            (77, "8e", "é"),
            (128, "93\\'fa", "日"),
            (129, "b0\\'a1", "가"),
            (134, "c4\\'e3", "你"),
            (136, "a7\\'41", "你"),
            (161, "e1", "α"),
            (162, "fe", "ş"),
            (163, "fe", "₫"),
            (177, "e0", "א"),
            (178, "c7", "ا"),
            (186, "e0", "ą"),
            (204, "e0", "а"),
            (222, "a1", "ก"),
            (238, "b3", "ł"),
            (254, "8e", "Ä"),
            (255, "9d", "Ø"),
            // Nobody knows this one: that of the text.
            (99, "80", "€"),
        ] {
            let rtf = format!("{{\\fonttbl{{\\f1\\fcharset{charset} A;}}}}\\f1\\'{byte}");
            assert_eq!(rich(&rtf), letter, "{charset}");
        }
    }

    #[test]
    fn words_that_are_characters() {
        let words =
            "\\lquote a\\rquote\\ldblquote b\\rdblquote\\bullet\\endash\\emdash\\tab c\\line d";
        assert_eq!(rich(words), "‘a’“b”•–—\tc\r\nd");
        let html = format!("{{\\rtf1\\ansi\\fromhtml1 {words}}}");
        assert_eq!(
            read(html.as_bytes()).unwrap().content,
            "&lsquo;a&rsquo;&ldquo;b&rdquo;&bull;&ndash;&mdash;\tc\r\nd"
        );
    }

    #[test]
    fn letters_have_the_code_page_of_their_font() {
        let fonts = "{\\fonttbl{\\f0\\fcharset204 A;}{\\f1\\fcharset162 B;}{\\f2\\cpg1253 C;}{\\f3\\fcharset1 D;}}";
        assert_eq!(
            html(&format!(
                "{fonts}\\f0\\'cf{{\\f1\\'fe}}\\'cf\\f2\\'e1\\f3\\'fe\\plain\\'fe"
            )),
            "ПşПαþþ"
        );
        // Inside the original it is that of the file, whatever the font.
        assert_eq!(html(&format!("{fonts}\\f0{{\\*\\htmltag \\'fe}}")), "þ");
        // A font that is set where nothing is shown counts too.
        assert_eq!(html(&format!("{fonts}\\htmlrtf\\f0 x\\htmlrtf0\\'cf")), "П");
        // Two bytes for one letter, written apart.
        assert_eq!(
            html("{\\fonttbl{\\f0\\fcharset128 A;}}\\f0\\'93\\'fa"),
            "日"
        );
    }

    #[test]
    fn unicode_and_what_stands_in_for_it() {
        assert_eq!(
            html("a\\u252 ?b\\u-10179 ?\\u-8704 ?c"),
            "a&#xFC;b&#x1F600;c"
        );
        assert_eq!(rich("a\\u252 ?b\\u-10179 ?\\u-8704 ?c"), "aüb😀c");
        assert_eq!(
            rich("\\uc2\\u8364 EUx{\\uc0\\u8364 y}\\u8364\\'80\\'80z"),
            "€x€y€z"
        );
        // Half a character, twice and at the end.
        assert_eq!(
            rich("\\uc0\\u-10179 \\u-10179 a\\u-8704 \\u-10179"),
            "\u{fffd}\u{fffd}a\u{fffd}\u{fffd}"
        );
        // The end of a group ends it too.
        assert_eq!(rich("{\\uc5\\u252 }abc"), "üabc");
        assert_eq!(rich("{\\upr{old}{\\*\\ud{n\\u252 ?w}}}"), "nüw");
    }

    #[test]
    fn rich_text_gives_its_text_only() {
        assert_eq!(
            rich(
                "{\\info{\\author Mara}}{\\stylesheet{\\s0 Normal;}}{\\*\\generator X;}a\\par b\\tab c\\~d\\_e\\ldblquote f\\rdblquote\\\ng"
            ),
            "a\r\nb\tc\u{a0}d\u{2011}e\u{201c}f\u{201d}\r\ng"
        );
        assert_eq!(
            rich(
                "{\\field{\\*\\fldinst{HYPERLINK \"x\"}}{\\fldrslt{link}}}{\\pict 00ff}{\\pict\\bin3 }}}}!"
            ),
            "link!"
        );
    }

    #[test]
    fn plain_text_comes_back() {
        let text = read(
            b"{\\rtf1\\ansi\\fromtext \\fbidi \\deff0{\\fonttbl{\\f0 A;}}a\\par\r\nb \\{\\}}junk",
        )
        .unwrap();
        assert_eq!(
            (text.kind, text.content.as_str()),
            (Kind::Plain, "a\r\nb {}")
        );
        // It has to say so at the start.
        let late = read(b"{\\rtf1 a\\fromhtml1 b}").unwrap();
        assert_eq!(late.kind, Kind::Rich);
        assert_eq!(read(b"text"), None);
        assert_eq!(format!("{text:?}"), "Text(Plain, 7 bytes)");
    }

    #[test]
    fn code_pages_of_the_file() {
        for (word, text) in [
            ("mac", "é"),
            ("pc", "Ä"),
            ("pca", "Ä"),
            ("ansi", "Ž"),
            ("ansi\\ansicpg1251", "Ћ"),
            ("ansi\\ansicpg0", "Ž"),
        ] {
            assert_eq!(
                read(format!("{{\\rtf1\\{word}\\'8e}}").as_bytes())
                    .unwrap()
                    .content,
                text
            );
        }
    }

    #[test]
    fn depth_is_no_danger() {
        let deep = format!(
            "{{\\rtf1 {}a{}b}}",
            "{".repeat(100_000),
            "}".repeat(100_000)
        );
        assert_eq!(read(deep.as_bytes()).unwrap().content, "ab");
        let open = format!("{{\\rtf1 {}", "{".repeat(100_000));
        assert_eq!(read(open.as_bytes()).unwrap().content, "");
    }

    proptest! {
        #[test]
        fn any_text_is_read(rtf in "(\\{|\\}|\\\\(u|uc|f|htmlrtf|\\*\\\\htmltag|bin|fonttbl|upr|par|fcharset)-?[0-9]{0,6} ?|\\\\'[0-9a-f]{2}|[a-z?]){0,60}") {
            let rtf = format!("{{\\rtf1\\fromhtml1 {rtf}");
            let text = read(rtf.as_bytes()).unwrap();
            prop_assert!(text.content.len() <= rtf.len() * 4);
        }
    }
}
