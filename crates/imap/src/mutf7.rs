//! Folder names: modified UTF-7 (RFC 3501 §5.1.3) or UTF-8, and what is neither.

use std::fmt;

use base64::Engine as _;
use base64::alphabet::Alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

/// The longest folder name taken from a server or sent to one, in bytes.
const MAX_LEN: usize = 4096;

/// Base64 with `,` for `/` and without padding.
pub(crate) const ENGINE: GeneralPurpose = GeneralPurpose::new(
    &match Alphabet::new("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,") {
        Ok(alphabet) => alphabet,
        // The 64 characters above are all different; checked when this is compiled.
        Err(_) => panic!("not an alphabet"),
    },
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::RequireNone),
);

/// Writes a name in modified UTF-7.
pub(crate) fn encode(name: &str) -> String {
    let mut out = String::new();
    let mut units: Vec<u8> = Vec::new();
    let flush = |units: &mut Vec<u8>, out: &mut String| {
        if !units.is_empty() {
            out.push('&');
            out.push_str(&ENGINE.encode(&*units));
            out.push('-');
            units.clear();
        }
    };
    for c in name.chars() {
        if matches!(c, ' '..='~') {
            flush(&mut units, &mut out);
            out.push(c);
            if c == '&' {
                out.push('-');
            }
        } else {
            let mut buffer = [0; 2];
            for unit in c.encode_utf16(&mut buffer) {
                units.extend_from_slice(&unit.to_be_bytes());
            }
        }
    }
    flush(&mut units, &mut out);
    out
}

/// Reads modified UTF-7; `None` when it is not.
pub(crate) fn decode(raw: &[u8]) -> Option<String> {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        match byte {
            b'&' => {
                let end = rest.iter().position(|b| *b == b'-')?;
                let coded = &rest[..end];
                rest = &rest[end + 1..];
                if coded.is_empty() {
                    out.push('&');
                    continue;
                }
                let bytes = ENGINE.decode(coded).ok()?;
                if bytes.len() % 2 != 0 {
                    return None;
                }
                let units = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_be_bytes(*pair));
                for c in char::decode_utf16(units) {
                    out.push(c.ok()?);
                }
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => return None,
        }
    }
    Some(out)
}

/// The name of a folder on the server, its whole path.
///
/// It is kept as text when the server's spelling can be made again from the text, and as the
/// server's own bytes when it cannot, so that every folder a server lists can be opened, however
/// it is spelled. [`MailboxName::address`] is the form to store; it stays right when the
/// server later speaks UTF-8 instead of UTF-7. `Debug` does not show the name: it can be personal.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MailboxName(Spelling);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Spelling {
    Text(String),
    Raw(Vec<u8>),
}

/// A folder name that cannot be used: empty, longer than 4 KB, or with a control character.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a usable folder name")]
pub struct InvalidName;

impl MailboxName {
    /// The inbox, which every server has.
    #[must_use]
    pub fn inbox() -> Self {
        Self(Spelling::Text("INBOX".to_owned()))
    }

    /// A folder at the top.
    ///
    /// # Errors
    ///
    /// [`InvalidName`].
    pub fn new(path: &str) -> Result<Self, InvalidName> {
        if path.is_empty() || path.len() > MAX_LEN || path.chars().any(char::is_control) {
            return Err(InvalidName);
        }
        if path.eq_ignore_ascii_case("INBOX") {
            return Ok(Self::inbox());
        }
        Ok(Self(Spelling::Text(path.to_owned())))
    }

    /// The folder `leaf` inside this one. `delimiter` is what the server puts between them.
    ///
    /// # Errors
    ///
    /// [`InvalidName`], also when the leaf has the delimiter in it, or a wildcard (`*`, `%`), which
    /// some servers refuse and none lists reliably.
    pub fn child(&self, delimiter: char, leaf: &str) -> Result<Self, InvalidName> {
        check_leaf(Some(delimiter), leaf)?;
        match &self.0 {
            Spelling::Text(parent) => Self::new(&format!("{parent}{delimiter}{leaf}")),
            // The parent's bytes have to stay as they are; the rest is ordinary UTF-7 behind them.
            Spelling::Raw(parent) => {
                let mut raw = parent.clone();
                raw.extend_from_slice(encode(&format!("{delimiter}{leaf}")).as_bytes());
                if raw.len() > MAX_LEN {
                    return Err(InvalidName);
                }
                Ok(Self(Spelling::Raw(raw)))
            }
        }
    }

    /// Whether this is the inbox.
    #[must_use]
    pub fn is_inbox(&self) -> bool {
        matches!(&self.0, Spelling::Text(name) if name == "INBOX")
    }

    /// The whole path as text; what cannot be decoded has replacement characters.
    #[must_use]
    pub fn to_text(&self) -> String {
        match &self.0 {
            Spelling::Text(text) => text.clone(),
            Spelling::Raw(raw) => String::from_utf8_lossy(raw).into_owned(),
        }
    }

    /// The form to keep: `t:` and the text, or `x:` and the server's bytes in hexadecimal.
    #[must_use]
    pub fn address(&self) -> String {
        match &self.0 {
            Spelling::Text(text) => format!("t:{text}"),
            Spelling::Raw(raw) => {
                use fmt::Write as _;
                raw.iter().fold("x:".to_owned(), |mut text, byte| {
                    // Writing to a string cannot fail.
                    let _ = write!(text, "{byte:02x}");
                    text
                })
            }
        }
    }

    /// Reads [`MailboxName::address`] back.
    ///
    /// # Errors
    ///
    /// [`InvalidName`] when it is none.
    pub fn from_address(address: &str) -> Result<Self, InvalidName> {
        if let Some(text) = address.strip_prefix("t:") {
            return Self::new(text);
        }
        let hex = address.strip_prefix("x:").ok_or(InvalidName)?.as_bytes();
        if hex.is_empty() || hex.len() % 2 != 0 || hex.len() > 2 * MAX_LEN {
            return Err(InvalidName);
        }
        let raw = hex
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                let digit = |b: u8| {
                    char::from(b)
                        .to_digit(16)
                        .and_then(|d| u8::try_from(d).ok())
                };
                Some(digit(pair[0])? << 4 | digit(pair[1])?)
            })
            .collect::<Option<Vec<u8>>>()
            .ok_or(InvalidName)?;
        if raw.iter().any(|b| matches!(b, 0 | b'\r' | b'\n')) {
            return Err(InvalidName);
        }
        Ok(Self(Spelling::Raw(raw)))
    }

    /// Reads a name as the server wrote it. `None` for one that cannot be sent back.
    pub(crate) fn from_wire(raw: &[u8], utf8: bool) -> Option<Self> {
        if raw.is_empty()
            || raw.len() > MAX_LEN
            || raw.iter().any(|b| matches!(b, 0 | b'\r' | b'\n'))
        {
            return None;
        }
        let text = if utf8 {
            std::str::from_utf8(raw).ok().map(str::to_owned)
        } else {
            // A spelling that is not the one we would write is kept as it is.
            decode(raw).filter(|text| encode(text).as_bytes() == raw)
        };
        Some(
            text.and_then(|text| Self::new(&text).ok())
                .unwrap_or_else(|| Self(Spelling::Raw(raw.to_vec()))),
        )
    }

    /// The bytes to send.
    pub(crate) fn to_wire(&self, utf8: bool) -> Vec<u8> {
        match &self.0 {
            Spelling::Text(text) if utf8 => text.as_bytes().to_vec(),
            Spelling::Text(text) => encode(text).into_bytes(),
            Spelling::Raw(raw) => raw.clone(),
        }
    }

    /// The part behind the last delimiter, as text, and the parent.
    #[must_use]
    pub fn split_leaf(&self, delimiter: Option<char>) -> (Option<Self>, String) {
        let Some(delimiter) = delimiter else {
            return (None, self.to_text());
        };
        match &self.0 {
            Spelling::Text(text) => match text.rsplit_once(delimiter) {
                Some((parent, leaf)) if !parent.is_empty() && !leaf.is_empty() => {
                    (Self::new(parent).ok(), leaf.to_owned())
                }
                _ => (None, text.clone()),
            },
            Spelling::Raw(raw) => {
                let mut buffer = [0; 4];
                let mark = delimiter.encode_utf8(&mut buffer).as_bytes();
                let found = raw
                    .windows(mark.len())
                    .rposition(|window| window == mark)
                    .filter(|at| *at > 0 && at + mark.len() < raw.len());
                match found {
                    Some(at) => (
                        // The parent of a name in our own spelling may be in it as well.
                        Self::from_wire(&raw[..at], false),
                        String::from_utf8_lossy(&raw[at + mark.len()..]).into_owned(),
                    ),
                    None => (None, self.to_text()),
                }
            }
        }
    }
}

/// Whether `leaf` can be one folder's own name.
pub(crate) fn check_leaf(delimiter: Option<char>, leaf: &str) -> Result<(), InvalidName> {
    let wrong = leaf.trim().is_empty()
        || leaf
            .chars()
            .any(|c| Some(c) == delimiter || matches!(c, '*' | '%') || c.is_control());
    if wrong { Err(InvalidName) } else { Ok(()) }
}

impl fmt::Debug for MailboxName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match (&self.0, self.is_inbox()) {
            (_, true) => "MailboxName(INBOX)",
            (Spelling::Text(_), _) => "MailboxName([text])",
            (Spelling::Raw(_), _) => "MailboxName([raw])",
        })
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn names_as_in_the_rfc() {
        for (coded, text) in [
            ("~peter/mail/&U,BTFw-/&ZeVnLIqe-", "~peter/mail/台北/日本語"),
            ("Entw&APw-rfe", "Entwürfe"),
            ("Tom &- Jerry", "Tom & Jerry"),
            ("&2D3eAA-", "😀"),
            ("", ""),
        ] {
            assert_eq!(decode(coded.as_bytes()).as_deref(), Some(text));
            assert_eq!(encode(text), coded);
        }
        for wrong in [
            "&", "&AB", "&A-", "&AP-", "&2D0-", "&AP w-", "\u{fc}", "a\x01",
        ] {
            assert_eq!(decode(wrong.as_bytes()), None, "{wrong}");
        }
    }

    #[test]
    fn a_strange_spelling_is_sent_back_as_it_came() {
        // Base64 where plain letters would do, unused bits set, Latin-1, UTF-8 without leave.
        for raw in [
            &b"&AEE-"[..],
            b"Entw&AP1-",
            b"Entw\xfcrfe",
            "Entwürfe".as_bytes(),
            b"a\x01b",
        ] {
            let name = MailboxName::from_wire(raw, false).unwrap();
            assert_eq!(name.to_wire(false), raw);
            assert_eq!(name.to_wire(true), raw);
            assert_ne!(name.to_text(), "");
            assert_eq!(MailboxName::from_address(&name.address()), Ok(name));
        }
        assert_eq!(MailboxName::from_wire(b"a\0", false), None);
        assert_eq!(MailboxName::from_wire(b"", true), None);
        assert_eq!(MailboxName::from_wire(&[b'a'; MAX_LEN + 1], true), None);
    }

    #[test]
    fn a_name_survives_a_server_that_changes_to_utf_8() {
        let name = MailboxName::from_wire(b"Entw&APw-rfe &- mehr", false).unwrap();
        assert_eq!(
            name,
            MailboxName::from_wire("Entwürfe & mehr".as_bytes(), true).unwrap()
        );
        assert_eq!(name.address(), "t:Entwürfe & mehr");
        assert_eq!(name.to_wire(false), b"Entw&APw-rfe &- mehr");
    }

    #[test]
    fn the_inbox_is_the_inbox_however_it_is_written() {
        assert_eq!(
            MailboxName::from_wire(b"inbox", false),
            Some(MailboxName::inbox())
        );
        assert!(MailboxName::new("Inbox").unwrap().is_inbox());
        assert!(!MailboxName::new("INBOX/a").unwrap().is_inbox());
    }

    #[test]
    fn children_and_parents() {
        let parent = MailboxName::new("Ablage").unwrap();
        let child = parent.child('/', "Übung").unwrap();
        assert_eq!(child.to_text(), "Ablage/Übung");
        assert_eq!(
            child.split_leaf(Some('/')),
            (Some(parent.clone()), "Übung".to_owned())
        );
        assert_eq!(child.split_leaf(None), (None, "Ablage/Übung".to_owned()));
        assert_eq!(parent.split_leaf(Some('/')), (None, "Ablage".to_owned()));
        for leaf in ["", "  ", "a/b", "a*", "%", "a\r\nb", "\0"] {
            assert_eq!(parent.child('/', leaf), Err(InvalidName), "{leaf:?}");
        }
        let raw = MailboxName::from_wire(b"Entw\xfcrfe", false).unwrap();
        let inside = raw.child('.', "ä").unwrap();
        assert_eq!(inside.to_wire(false), b"Entw\xfcrfe.&AOQ-");
        assert_eq!(inside.split_leaf(Some('.')).0, Some(raw));
        for wrong in [
            "", "a", "t:", "x:", "x:0", "x:zz", "x:00", "x:0d0a", "t:a\nb",
        ] {
            assert_eq!(
                MailboxName::from_address(wrong),
                Err(InvalidName),
                "{wrong:?}"
            );
        }
    }

    #[test]
    fn debug_shows_no_name() {
        let name = MailboxName::new("Divorce").unwrap();
        assert_eq!(format!("{name:?}"), "MailboxName([text])");
        assert_eq!(format!("{:?}", MailboxName::inbox()), "MailboxName(INBOX)");
    }

    proptest! {
        #[test]
        fn written_then_read_is_the_same(text in "\\PC{0,40}") {
            let decoded = decode(encode(&text).as_bytes());
            prop_assert_eq!(decoded.as_deref(), Some(text.as_str()));
        }

        #[test]
        fn any_bytes_come_back(raw in proptest::collection::vec(any::<u8>(), 0..40), utf8: bool) {
            if let Some(name) = MailboxName::from_wire(&raw, utf8) {
                if !name.is_inbox() {
                    prop_assert_eq!(name.to_wire(utf8), raw);
                }
                prop_assert_eq!(MailboxName::from_address(&name.address()), Ok(name));
            }
        }
    }
}
