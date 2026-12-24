//! The values of header fields (RFC 5322, 2045, 2047, 2231), read from the text of one field.
//!
//! Every function here takes the text after the colon, line breaks included, and costs time in
//! proportion to it, whatever it says.

pub(crate) mod address;
pub(crate) mod authentication;
pub(crate) mod date;
pub(crate) mod parameter;
pub(crate) mod word;

/// `text` without the breaks a long line was folded with; the white space after each stays.
pub(crate) fn unfold(text: &str) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    text.replace("\r\n", "").replace('\n', "")
}
