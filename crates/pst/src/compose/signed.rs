//! Signed and encrypted messages ([MS-OXOSMIME] 2.1.3): Outlook keeps their whole body as one file, exactly as it
//! came, and so it goes out again. Changing a byte would break the signature.

use std::io::{Read, Seek, Write};

use super::files::{MAX_FILE, Part, Source};
use super::splice::Base64;
use super::{Composer, Named, add_content, end_content, id};
use crate::LossKind;
use crate::error::{Damage, Fault, whole};
use crate::ltp::Props;
use crate::names::{INTERNET_HEADERS, Names};

/// How far into the file its own header is looked for.
const MAX_HEADER: usize = 64 * 1024;

/// The body of such a message.
#[derive(Debug)]
pub(super) struct Original {
    part: Part,
    /// The header fields it gets.
    header: String,
    /// How many bytes at the start of the file are its own header, that is not taken: a signed text brings it.
    skipped: u64,
    is_base64: bool,
}

/// The start of a file, and what the end of its header leaves.
struct Start {
    fields: Vec<(String, String)>,
    length: usize,
}

/// Reads the header at the start of a file; `None` when there is none.
fn header_of(bytes: &[u8]) -> Option<Start> {
    let mut at = 0;
    let mut fields = Vec::<(String, String)>::new();
    loop {
        let end = at + bytes[at..].iter().position(|byte| *byte == b'\n')? + 1;
        let line = std::str::from_utf8(&bytes[at..end]).ok()?.trim_end();
        at = end;
        if line.is_empty() {
            let length = at;
            return (!fields.is_empty()).then_some(Start { fields, length });
        }
        if line.starts_with([' ', '\t']) {
            let (_, value) = fields.last_mut()?;
            value.push_str("\r\n");
            value.push_str(line);
        } else {
            let (name, value) = line.split_once(':')?;
            fields.push((name.to_owned(), value.trim_start().to_owned()));
        }
    }
}

/// What a cryptographic message is, by its type (RFC 5652, 14; RFC 5083), as S/MIME calls it.
fn smime_type(bytes: &[u8]) -> Option<&'static str> {
    // 1.2.840.113549.1.7 and .9.16.1
    const DATA: [u8; 8] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07];
    const CONTENT: [u8; 10] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x10, 0x01];
    let start = &bytes[..bytes.len().min(32)];
    let after = |number: &[u8]| {
        let at = start.windows(number.len()).position(|own| own == number)?;
        start.get(at + number.len()).copied()
    };
    match (after(&DATA), after(&CONTENT)) {
        (Some(2), _) => Some("signed-data"),
        (Some(3), _) => Some("enveloped-data"),
        (_, Some(23)) => Some("authEnveloped-data"),
        _ => None,
    }
}

/// Whether a header field can have this value: ASCII, in lines that are not too long, none of them empty.
fn is_safe(value: &str) -> bool {
    value.split("\r\n").enumerate().all(|(index, line)| {
        (index == 0 || line.starts_with([' ', '\t']))
            && !line.trim().is_empty()
            && line.len() < 900
            && line.bytes().all(|byte| matches!(byte, b' '..=b'~' | b'\t'))
    })
}

impl<R: Read + Seek> Composer<'_, R> {
    /// Makes the only file of a signed or encrypted message its body; `None` for every other message, and for one
    /// that is not built as it should be. The file stays in `parts` then.
    pub(super) fn original(
        &mut self,
        class: &str,
        props: &Props,
        parts: &mut Vec<Part>,
    ) -> Result<Option<Original>, Fault> {
        if !has_original(class) || parts.len() != 1 {
            return Ok(None);
        }
        let Some(part) = parts.pop() else {
            return Ok(None);
        };
        let Source::Property { props: file, id } = &part.source else {
            parts.push(part);
            return Ok(None);
        };
        let start = self.start_of(file, *id)?;
        let written = self
            .content_type(props)?
            .or_else(|| part.full_type.clone())
            .filter(|text| is_safe(text));
        let says_multipart = is_signed_text(class)
            || written
                .as_deref()
                .is_some_and(|text| text.to_ascii_lowercase().starts_with("multipart/"));
        // Of several types the last one counts.
        let multipart = header_of(&start)
            .filter(|_| says_multipart)
            .and_then(|own| {
                let field = own.fields.into_iter().rfind(|(name, value)| {
                    name.eq_ignore_ascii_case("Content-Type") && is_safe(value)
                });
                Some((format!("Content-Type: {}\r\n\r\n", field?.1), own.length))
            });
        let is_multipart = multipart.is_some();
        let read = multipart.or_else(|| {
            let kind = match (written, smime_type(&start)) {
                (Some(written), _) if written.contains("pkcs7-mime") => written,
                (_, Some(kind)) => {
                    format!("application/pkcs7-mime; smime-type={kind};\r\n name=\"smime.p7m\"")
                }
                _ => return None,
            };
            let header = format!(
                "Content-Type: {kind}\r\nContent-Transfer-Encoding: base64\r\n\
                 Content-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n"
            );
            Some((header, 0))
        });
        let Some((header, skipped)) = read else {
            parts.push(part);
            return Ok(None);
        };
        Ok(Some(Original {
            part,
            header,
            skipped: skipped as u64,
            is_base64: !is_multipart,
        }))
    }

    /// The first bytes of a file.
    fn start_of(&mut self, props: &Props, id: u16) -> Result<Vec<u8>, Fault> {
        let mut start = Vec::new();
        let read = props.stream(self.ndb, id, MAX_FILE, &mut |bytes| {
            start.extend_from_slice(bytes);
            if start.len() >= MAX_HEADER {
                return Err(Damage::Limit.into());
            }
            Ok(())
        });
        // What is damaged is found when it is written.
        let _ = whole(read)?;
        Ok(start)
    }

    /// The named property with the type of the body as it came.
    fn content_type(&mut self, props: &Props) -> Result<Option<String>, Fault> {
        if matches!(self.content_type, Named::NotLookedUp) {
            let names = whole(Names::read(self.ndb))?.unwrap_or_default();
            let number = names.text(&INTERNET_HEADERS, "Content-Type");
            self.content_type = number.map_or(Named::Missing, Named::Is);
        }
        match self.content_type {
            Named::Is(number) => self.text(props, number, None),
            Named::NotLookedUp | Named::Missing => Ok(None),
        }
    }

    /// Whether a message that is attached to another is ASCII in short lines when it is written. Everything made here
    /// is; what is kept as it came need not be.
    pub(super) fn is_seven_bit(&mut self, props: &Props) -> Result<bool, Fault> {
        let class = self.get(props, id::CLASS, LossKind::Details)?;
        let class = class.and_then(|class| class.text(None)).unwrap_or_default();
        if !has_original(&class) {
            return Ok(true);
        }
        let nodes = whole(self.ndb.sub_nodes(props.sub, crate::ids::ATTACHMENT, 2))?;
        let Ok([(_, node)]) = nodes.as_deref() else {
            return Ok(true);
        };
        let Ok(file) = whole(Props::open(self.ndb, *node))? else {
            return Ok(true);
        };
        // Only a text that is signed and readable goes out as it is, and that one begins with its header. Everything
        // else is written as base64: what is encrypted, a file that only looks like it, and an attached message, which
        // says for itself what it is. So on the way down to a file at most one message is encoded.
        if header_of(&self.start_of(&file, 0x3701)?).is_none() {
            return Ok(true);
        }
        let (mut is_safe, mut width, mut before) = (true, 0, 0);
        let read = file.stream(self.ndb, 0x3701, MAX_FILE, &mut |bytes| {
            for byte in bytes {
                width = if *byte == b'\n' { 0 } else { width + 1 };
                is_safe &= byte.is_ascii()
                    && *byte != 0
                    && width < 999
                    && (before == b'\r') == (*byte == b'\n');
                before = *byte;
            }
            if is_safe {
                Ok(())
            } else {
                Err(Damage::Limit.into())
            }
        });
        let _ = whole(read)?;
        Ok(is_safe)
    }

    /// Writes such a body.
    pub(super) fn write_original(
        &mut self,
        original: &Original,
        out: &mut dyn Write,
    ) -> Result<(), Fault> {
        out.write_all(original.header.as_bytes())
            .map_err(Fault::Output)?;
        let Source::Property { props, id } = &original.part.source else {
            return Ok(());
        };
        let content = &mut self.content;
        let read = if original.is_base64 {
            let mut lines = Base64::new(out);
            let read = props.stream(self.ndb, *id, MAX_FILE, &mut |bytes| {
                add_content(content, bytes);
                lines.write_all(bytes).map_err(Fault::Output)
            });
            lines.finish().map_err(Fault::Output)?;
            out.write_all(b"\r\n").map_err(Fault::Output)?;
            read
        } else {
            let mut skipped = original.skipped;
            props.stream(self.ndb, *id, MAX_FILE, &mut |bytes| {
                add_content(content, bytes);
                let start =
                    usize::try_from(skipped).map_or(bytes.len(), |left| left.min(bytes.len()));
                skipped -= start as u64;
                out.write_all(&bytes[start..]).map_err(Fault::Output)
            })
        };
        end_content(content);
        if !matches!(whole(read)?, Ok(Some((_, None)))) {
            self.lose(LossKind::Text, None);
        }
        Ok(())
    }
}

/// Whether the class of a message says that it is kept as it came.
pub(super) fn has_original(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class.rsplit('.').next() == Some("smime") || is_signed_text(&class)
}

/// Whether it says that everybody can read the text.
fn is_signed_text(class: &str) -> bool {
    class
        .to_ascii_lowercase()
        .ends_with(".smime.multipartsigned")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_of_a_file() {
        let start = header_of(
            b"MIME-Version: 1.0\r\nContent-Type: multipart/signed;\r\n boundary=a\r\n\r\n--a",
        )
        .unwrap();
        assert_eq!(start.length, 67);
        assert_eq!(start.fields[1].1, "multipart/signed;\r\n boundary=a");
        for bytes in [
            &b""[..],
            b"\r\n",
            b"no header\r\n\r\n",
            b" a\r\n\r\n",
            b"a: b\r\n",
            b"a: \xff\r\n\r\n",
        ] {
            assert!(header_of(bytes).is_none());
        }
        assert_eq!(header_of(b"a: b\n\nc").unwrap().length, 6);
    }

    #[test]
    fn kinds_of_cryptographic_messages() {
        let start = [
            0x30, 0x80, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07,
        ];
        assert_eq!(
            smime_type(&[&start[..], &[2]].concat()),
            Some("signed-data")
        );
        assert_eq!(
            smime_type(&[&start[..], &[3]].concat()),
            Some("enveloped-data")
        );
        assert_eq!(smime_type(&[&start[..], &[1]].concat()), None);
        assert_eq!(smime_type(&start), None);
        let sealed = [
            0x30, 0x80, 0x06, 0x0b, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x10, 0x01,
            0x17,
        ];
        assert_eq!(smime_type(&sealed), Some("authEnveloped-data"));
        assert_eq!(smime_type(b""), None);
    }

    #[test]
    fn values_that_can_stand_in_a_header() {
        assert!(is_safe("a/b;\r\n c=d"));
        for value in ["", "a\r\nb", "a\r\n \r\n b", "é", "a\nb", &"a".repeat(900)] {
            assert!(!is_safe(value), "{value:?}");
        }
    }

    #[test]
    fn classes() {
        assert!(has_original("IPM.Note.SMIME"));
        assert!(has_original("ipm.note.smime.MULTIPARTSIGNED"));
        assert!(!has_original("IPM.Note"));
    }
}
