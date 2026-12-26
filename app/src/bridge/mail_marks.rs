//! The words of a search, marked in an HTML message that is shown (ARCHITECTURE §7.2).
//!
//! The page itself runs no script. These two of ours run in an isolated world beside it: the first
//! reads the message's text, the search says where its words are in it (`Search.marksOf`, as for a
//! plain message), and the second marks those places with the CSS Custom Highlight API, which leaves
//! the page as it is. What goes into a script is numbers and names of ours, never a word of a
//! message or of a search.

use my_mail_sanitize::{Colour, LINE_ELEMENTS};

const READ: &str = include_str!("mail_marks_read.js");
const SHOW: &str = include_str!("mail_marks_show.js");

/// How much of a message is searched, in UTF-16 units: some 300 printed pages. It is read and searched
/// on Qt's thread.
const MAX_UNITS: usize = 1_000_000;

/// The script that answers with the text of the page.
pub(crate) fn read_script() -> String {
    let lines: Vec<String> = LINE_ELEMENTS
        .iter()
        .map(|name| format!("\"{name}\""))
        .collect();
    format!("{READ}(new Set([{}]), {MAX_UNITS})", lines.join(","))
}

/// The script that marks `marks` in the text read last (`start+length` pairs as
/// [`utf16_marks`](my_mail_core::utf16_marks) writes them), in place of what was marked before; none
/// takes the marks away. The words get a band in `band`, as opaque as `alpha` says, and are written in `text`,
/// which reads on it, whatever colour the message gave them.
pub(crate) fn show_script(marks: &str, band: Colour, alpha: u8, text: Colour) -> String {
    let places: Vec<String> = marks.split(' ').filter_map(place).collect();
    format!(
        "{SHOW}([{}], \"@media screen{{::highlight(my-mail-search){{background-color:{band}{alpha:02x};\
         color:{text};-webkit-text-fill-color:{text};text-shadow:none}}}}\")",
        places.join(",")
    )
}

/// `4+6` as `[4,6]`; only numbers get into a script.
fn place(pair: &str) -> Option<String> {
    let (start, length) = pair.split_once('+')?;
    let (start, length): (u32, u32) = (start.parse().ok()?, length.parse().ok()?);
    (length > 0).then(|| format!("[{start},{length}]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAND: Colour = Colour {
        red: 0xbf,
        green: 0xd2,
        blue: 0xe6,
    };
    const TEXT: Colour = Colour {
        red: 0,
        green: 0,
        blue: 0,
    };

    #[test]
    fn a_text_is_read_with_the_lines_the_search_knows() {
        let script = read_script();
        assert!(script.starts_with("//"));
        assert!(script.contains("(new Set([\"address\",\"article\","));
        assert!(script.ends_with("\"ul\"]), 1000000)"));
    }

    #[test]
    fn only_numbers_get_into_a_script() {
        let end = |marks: &str| {
            let script = show_script(marks, BAND, 0x59, TEXT);
            let (_, end) = script.rsplit_once("})\n").unwrap();
            end.to_owned()
        };
        assert!(end("4+6 20+6").starts_with("([[4,6],[20,6]], \"@media screen{::highlight("));
        assert!(end("4+6").contains("background-color:#bfd2e659;color:#000000;"));
        for nothing in [
            "",
            " ",
            "4",
            "4+0",
            "-1+2",
            "1+2]",
            "a+b",
            "1+99999999999",
            "alert(1)+2",
        ] {
            assert!(end(nothing).starts_with("([], "), "{nothing}");
        }
        assert!(end("x+1 7+1").starts_with("([[7,1]], "));
    }
}
