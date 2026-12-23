//! Cards in vCard 2.1, made 3.0. Outlook still exports them, and so do phones.
//!
//! What is different: words without `TYPE=` (`TEL;HOME:`), text as quoted-printable in a charset of its own,
//! only `;` escaped, and pictures as `BASE64`.

use crate::content::{Component, Property, from_charset};
use crate::text;

/// Encodings that 2.1 has as words of their own.
const ENCODINGS: [&str; 4] = ["QUOTED-PRINTABLE", "BASE64", "7BIT", "8BIT"];
/// Properties with parts between `;`.
const PARTS: [&str; 4] = ["N", "ADR", "ORG", "GEO"];

/// A card as 3.0 has it; other cards as they are, apart from words without `TYPE=`, which are written there too.
pub(super) fn modern(mut card: Component) -> Component {
    let is_old = card.value("VERSION") == Some("2.1");
    for property in card.properties_mut() {
        name_types(property);
        if is_old {
            modernise(property);
        }
    }
    if is_old {
        card.set(Property::raw("VERSION", "3.0"));
        // A card in a card (`AGENT`) has no place in 3.0.
        card.components_mut().clear();
    }
    card
}

fn name_types(property: &mut Property) {
    let bare: Vec<String> = property
        .parameters()
        .iter()
        .filter(|parameter| parameter.is_bare())
        .map(|parameter| parameter.name().to_owned())
        .collect();
    if bare.is_empty() {
        return;
    }
    property
        .parameters_mut()
        .retain(|parameter| !parameter.is_bare());
    let (encodings, types): (Vec<_>, Vec<_>) = bare.iter().map(String::as_str).partition(|word| {
        ENCODINGS
            .iter()
            .any(|known| known.eq_ignore_ascii_case(word))
    });
    if let Some(encoding) = encodings.first() {
        property.set_parameter("ENCODING", Some(encoding));
    }
    let known: Vec<String> = property.parameter_values("TYPE").collect();
    let all: Vec<&str> = known.iter().map(String::as_str).chain(types).collect();
    property.set_parameter_values("TYPE", &all);
}

fn modernise(property: &mut Property) {
    let is_binary = property.has("ENCODING", "BASE64") || property.has("ENCODING", "B");
    if is_binary {
        property.set_parameter("ENCODING", Some("b"));
        let value: String = property
            .value()
            .chars()
            .filter(|letter| !letter.is_whitespace())
            .collect();
        property.set_value(value);
        return;
    }
    let value = if property.has("ENCODING", "QUOTED-PRINTABLE") {
        let bytes = decode_quoted_printable(property.value());
        let charset = property.parameter("CHARSET");
        // Many say nothing, or something else, and mean UTF-8. Other charsets hardly ever look like it by chance.
        match String::from_utf8(bytes) {
            Ok(text) if !is_shifted(charset.as_deref()) => text,
            Ok(text) => from_charset(text.as_bytes(), charset.as_deref()),
            Err(error) => from_charset(error.as_bytes(), charset.as_deref()),
        }
    } else {
        property.value().to_owned()
    };
    property.set_parameter("ENCODING", None);
    property.set_parameter("CHARSET", None);
    let escape = |part: &str| text::escape(&part.replace("\\;", ";"));
    let value = if PARTS.iter().any(|name| property.is(name)) {
        let parts: Vec<String> = text::split(&value, ';').map(escape).collect();
        parts.join(";")
    } else {
        escape(&value)
    };
    property.set_value(value);
}

/// Whether letters of a charset are written with the bytes of ASCII, so that they look like UTF-8.
fn is_shifted(charset: Option<&str>) -> bool {
    charset.is_some_and(|charset| charset.trim().to_ascii_lowercase().starts_with("iso-2022"))
}

fn decode_quoted_printable(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let pair = bytes.get(at + 1..at + 3).filter(|_| *byte == b'=');
        let digit = |byte: u8| char::from(byte).to_digit(16);
        let read = pair.and_then(|pair| Some(digit(pair[0])? * 16 + digit(pair[1])?));
        if let Some(read) = read.and_then(|read| u8::try_from(read).ok()) {
            out.push(read);
            at += 3;
        } else {
            out.push(*byte);
            at += 1;
        }
    }
    out
}
