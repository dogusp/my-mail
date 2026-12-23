//! Text and JSON as Google sends them, cleaned before anything else sees them.

use my_mail_ical::zone_named;
use my_mail_model::{Timestamp, is_bidi_control};
use serde_json::{Map, Value};

pub(crate) use my_mail_gmail::service::{identifier, one_line};

/// The longest line kept, in characters.
pub(crate) const MAX_LINE: usize = 1_024;
/// The longest text of several lines kept, in characters.
pub(crate) const MAX_TEXT: usize = 512 * 1_024;

/// A string of an object as one clean line; empty when it is not there.
pub(crate) fn line(object: &Map<String, Value>, name: &str) -> String {
    object
        .get(name)
        .and_then(Value::as_str)
        .map(|text| one_line(text, MAX_LINE))
        .unwrap_or_default()
}

/// Whether a switch of an object is on; `usual` when it is not there.
pub(crate) fn flag(object: &Map<String, Value>, name: &str, usual: bool) -> bool {
    object.get(name).and_then(Value::as_bool).unwrap_or(usual)
}

/// Text with its line breaks, and without what changes unseen how it reads.
pub(crate) fn many_lines(text: &str) -> String {
    let kept = |c: &char| !is_bidi_control(*c) && (!c.is_control() || matches!(c, '\n' | '\t'));
    let text: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(kept)
        .take(MAX_TEXT)
        .collect();
    text.trim().to_owned()
}

/// A moment as Google writes it, with any offset (RFC 3339).
pub(crate) fn moment(text: &str) -> Option<jiff::Timestamp> {
    (text.len() <= 64).then(|| text.parse().ok()).flatten()
}

/// The same for the rest of my-mail.
pub(crate) fn timestamp(value: Option<&Value>) -> Option<Timestamp> {
    moment(value?.as_str()?).map(|at| Timestamp::from_unix_millis(at.as_millisecond()))
}

/// A moment as Google takes it: "an RFC3339 timestamp with mandatory time zone offset". `None` beyond the
/// years a calendar has.
pub(crate) fn written(at: Timestamp) -> Option<String> {
    let at = jiff::Timestamp::from_millisecond(at.unix_millis()).ok()?;
    let clock = jiff::tz::Offset::UTC.to_datetime(at);
    (1..=9999)
        .contains(&clock.year())
        .then(|| format!("{}Z", clock.strftime("%Y-%m-%dT%H:%M:%S")))
}

/// The name of a zone as Google takes it: "formatted as an IANA Time Zone Database name".
pub(crate) fn iana_name(zone: &str) -> Option<String> {
    zone_named(zone)?.iana_name().map(str::to_owned)
}

/// Where a tag leads or what it shows: the values of its `href` and `src`.
fn links(tag: &str) -> String {
    let mut found = String::new();
    let mut rest = tag;
    while let Some(at) = rest.find('=') {
        let name = rest[..at].trim_end();
        let is_link = ["href", "src"].iter().any(|known| {
            let start = name.len().checked_sub(known.len());
            start
                .and_then(|start| name.get(start..))
                .is_some_and(|name| name.eq_ignore_ascii_case(known))
        });
        let value = rest[at + 1..].trim_start();
        let (value, after) = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split_once(quote).unwrap_or((&value[1..], "")),
            _ => value.split_once(char::is_whitespace).unwrap_or((value, "")),
        };
        if is_link {
            found.push('<');
            found.push_str(value.trim());
            found.push('>');
        }
        rest = after;
    }
    found
}

/// The words of a text that may be HTML and where its links lead, however it is laid out. Only for comparing.
pub(crate) fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Without a further `>` nothing is a tag any more: looked for once, however many `<` there are.
    let mut has_end = true;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        let begins_tag = has_end
            && letter == '<'
            && rest
                .starts_with(|next: char| next.is_ascii_alphabetic() || matches!(next, '/' | '!'));
        let end = if begins_tag { rest.find('>') } else { None };
        has_end &= end.is_some() || !begins_tag;
        match end {
            Some(end) => {
                out.push_str(&links(&rest[..end]));
                rest = &rest[end + 1..];
            }
            None if letter.is_whitespace() => {}
            None => out.push(letter),
        }
    }
    out.replace("&nbsp;", "").replace("&amp;", "&")
}

/// 128 random bits.
pub(crate) fn random() -> Option<u128> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(u128::from_be_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_have_any_offset() {
        let at = |text| moment(text).map(jiff::Timestamp::as_second);
        assert_eq!(at("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(at("1970-01-01T00:00:01.5Z"), Some(1));
        assert_eq!(at("1970-01-01T00:00:01"), None);
        assert_eq!(at(&"1".repeat(65)), None);
        assert_eq!(
            written(Timestamp::from_unix_millis(1_999)).as_deref(),
            Some("1970-01-01T00:00:01Z")
        );
        assert_eq!(written(Timestamp::from_unix_millis(i64::MAX)), None);
    }

    #[test]
    fn zones_are_named_as_iana_does() {
        assert_eq!(iana_name("Europe/Berlin").as_deref(), Some("Europe/Berlin"));
        assert_eq!(
            iana_name("W. Europe Standard Time").as_deref(),
            Some("Europe/Berlin")
        );
        assert_eq!(iana_name("Nowhere/Land"), None);
    }

    #[test]
    fn texts_are_clean_and_compared_by_their_words() {
        assert_eq!(many_lines(" a\r\n\tb\u{202e}\u{7} "), "a\n\tb");
        assert_eq!(words("<p>Tom &amp; <b>Ada</b></p>"), words("Tom & Ada\n"));
        assert_ne!(words("a < b"), words("a"));
        assert_ne!(words("a <b"), words("a"));
        let link = |to: &str| words(&format!("<a class=\"x\" href={to}>Join</a>"));
        assert_eq!(
            link("\"https://a.example/?a&amp;b\""),
            link("'https://a.example/?a&b'  rel=x")
        );
        assert_eq!(link("https://a.example"), link("'https://a.example'"));
        assert_ne!(link("'https://a.example/'"), link("'https://b.example/'"));
        assert_ne!(link("'https://a.example/'"), words("Join"));
        assert_eq!(words("<b é='>x"), "x");
    }
}
