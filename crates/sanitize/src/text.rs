//! Characters of a message's text that are not shown as written: controls and the characters that
//! turn text around.

use my_mail_model::is_default_ignorable;

/// What happens to a character of the text.
enum Fate {
    Keep,
    Replace(char),
    Remove,
}

/// Controls would not survive being written and parsed again (a carriage return becomes a line
/// feed, a NUL disappears), and the two directional overrides (U+202D and U+202E) show text
/// backwards: `moc.elpmaxe` reads as `example.com`. The marks and embeddings that right-to-left
/// mail really uses stay. A byte order mark is only invisible.
fn fate(c: char) -> Fate {
    match c {
        '\n' | '\t' => Fate::Keep,
        '\r' => Fate::Replace('\n'),
        '\u{202D}' | '\u{202E}' | '\u{FEFF}' => Fate::Remove,
        c if c.is_control() => Fate::Remove,
        _ => Fate::Keep,
    }
}

/// The characters of a text node as they are written.
pub(crate) fn clean_chars(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter_map(|c| match fate(c) {
        Fate::Keep => Some(c),
        Fate::Replace(other) => Some(other),
        Fate::Remove => None,
    })
}

/// What of a text draws lines, fills areas or shows pictures, and so could make a box around words that
/// looks like one of ours (ARCHITECTURE §7.2). It is looked for in the text as a whole: some signs are
/// harmless alone, as in front of an item, and draw a line or a bar in a row.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Drawing {
    /// The last sign was one that draws in a row.
    after_shape: bool,
    /// How many marks stand on the last letter.
    marks: u8,
}

/// The most marks a letter has in any language: Vietnamese and Hebrew need two, Tibetan and Arabic three.
const MOST_MARKS: u8 = 3;

impl Drawing {
    /// Whether `text` draws, after what was read before.
    pub(crate) fn draws(&mut self, text: &str) -> bool {
        text.chars().any(|c| self.draws_with(c))
    }

    fn draws_with(&mut self, c: char) -> bool {
        // What stands between two shapes does not part them.
        if c.is_whitespace() || is_default_ignorable(c) {
            return false;
        }
        if is_combining(c) {
            self.marks = self.marks.saturating_add(1);
            return self.marks > MOST_MARKS || is_drawing(c);
        }
        self.marks = 0;
        let is_shape = matches!(c, '\u{25A0}'..='\u{25FF}');
        let in_row = is_shape && std::mem::replace(&mut self.after_shape, is_shape);
        self.after_shape = is_shape;
        in_row || is_drawing(c)
    }
}

const fn is_combining(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

/// Characters that draw by themselves.
const fn is_drawing(c: char) -> bool {
    matches!(c,
        // Lines over, under and through letters, which join from one letter to the next.
        '\u{0305}' | '\u{0332}' | '\u{0333}' | '\u{0335}'..='\u{0338}' | '\u{033F}' | '\u{0347}'
        | '\u{035C}'..='\u{0362}' | '\u{FE20}'..='\u{FE2F}'
        // Lines through and boxes around a letter; not U+20E3, the keycap of emoji.
        | '\u{20D0}'..='\u{20E2}' | '\u{20E4}'..='\u{20FF}'
        // Upright and level bars, parts of large brackets, scan lines.
        | '\u{2016}' | '\u{2017}' | '\u{203E}' | '\u{2223}' | '\u{2225}' | '\u{2320}' | '\u{2321}'
        | '\u{237F}' | '\u{239B}'..='\u{23BF}' | '\u{23D0}' | '\u{23DA}'..='\u{23E1}'
        | '\u{2758}'..='\u{275A}' | '\u{2980}' | '\u{2AFC}' | '\u{2AFF}' | '\u{2E3A}' | '\u{2E3B}'
        // Box drawing and blocks.
        | '\u{2500}'..='\u{259F}'
        // Triangles and quarters that fill the corners of their place.
        | '\u{25D8}'..='\u{25E5}' | '\u{25E7}'..='\u{25EE}' | '\u{25F0}'..='\u{25FF}'
        // Braille patterns.
        | '\u{2800}'..='\u{28FF}'
        // Large and coloured squares.
        | '\u{2B1B}'..='\u{2B1E}' | '\u{1F532}'..='\u{1F533}' | '\u{1F7E0}'..='\u{1F7F0}'
        | '\u{1F780}'..='\u{1F7DF}'
        // Signs of three and six lines, of the I Ching and others.
        | '\u{2630}'..='\u{2637}' | '\u{268A}'..='\u{268F}' | '\u{4DC0}'..='\u{4DFF}'
        | '\u{1D300}'..='\u{1D37F}'
        // Bars and dashes for upright text and overlines of Chinese and Japanese, half-width shapes.
        | '\u{3013}' | '\u{3030}' | '\u{303F}' | '\u{31C0}'..='\u{31EF}' | '\u{FE30}'..='\u{FE4F}'
        | '\u{FF5C}' | '\u{FF3F}' | '\u{FFE3}' | '\u{FFE8}'..='\u{FFEE}'
        // Staves of music, frames of names in hieroglyphs, tiles and cards.
        | '\u{1D100}'..='\u{1D11B}' | '\u{13250}'..='\u{13286}' | '\u{13379}'..='\u{1337B}'
        | '\u{1342F}'..='\u{13455}' | '\u{1F000}'..='\u{1F0FF}'
        // Letters in boxes.
        | '\u{1F130}'..='\u{1F149}' | '\u{1F150}'..='\u{1F16B}' | '\u{1F170}'..='\u{1F189}'
        // Pictures of old computers.
        | '\u{1CC00}'..='\u{1CEBF}' | '\u{1FB00}'..='\u{1FBFF}'
        // Whatever a font of the user's has there.
        | '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}')
}

/// An attribute's value as it is written: like text, on one line.
pub(crate) fn clean_attribute(value: &str) -> String {
    clean_chars(value)
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .collect()
}

/// Text for the interface, on one line of at most `max_chars` characters: no invisible characters,
/// and white space collapsed to single spaces.
pub(crate) fn one_line(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let visible = text
        .chars()
        .filter(|c| !is_default_ignorable(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    for word in visible.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if let Some((end, _)) = out.char_indices().nth(max_chars) {
        out.truncate(end);
        out.truncate(out.trim_end().len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(raw: &str) -> String {
        clean_chars(raw).collect()
    }

    #[test]
    fn controls_and_overrides_are_removed_from_text() {
        assert_eq!(text("a\r\nb\tc\0\u{1b}\u{7f}\u{85}d"), "a\n\nb\tcd");
        assert_eq!(text("\u{feff}\u{202e}moc\u{202d}"), "moc");
        // Marks, embeddings and joiners are part of real text.
        assert_eq!(
            text("\u{200f}\u{202b}א\u{202c}\u{200d}"),
            "\u{200f}\u{202b}א\u{202c}\u{200d}"
        );
        assert_eq!(clean_attribute("a\r\n\tb"), "a   b");
    }

    #[test]
    fn a_line_is_visible_text_only() {
        assert_eq!(one_line("  a \n\t b\u{200b}c\u{0}d ", 100), "a bc d");
        assert_eq!(one_line("abc def", 4), "abc");
        assert_eq!(one_line("abc def", 5), "abc d");
        assert_eq!(one_line("ééé", 2), "éé");
        assert_eq!(one_line("\u{202e}", 5), "");
    }
}
