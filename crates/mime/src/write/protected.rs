//! A body that is signed or encrypted, around bytes somebody else made (RFC 1847, 3156, 8551).

use std::fmt;
use std::io::{self, Read, Write};

use super::encode::{MAX_LINE, write_base64};
use super::field::{Value, write_field};
use super::sealed::{PgpMessage, check_smime};
use super::{FileContent, WriteError, output, write_encoding, write_multipart_header};
use crate::line_ends::CrlfWriter;

/// The hash a signature was made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hash {
    /// SHA-256.
    Sha256,
    /// SHA-384.
    Sha384,
    /// SHA-512.
    Sha512,
}

impl Hash {
    pub(super) const fn size(self) -> &'static str {
        match self {
            Self::Sha256 => "256",
            Self::Sha384 => "384",
            Self::Sha512 => "512",
        }
    }
}

/// A protected body.
///
/// `entity` is what [`Covered::write_payload`](super::Covered::write_payload) wrote and the signature
/// was made over. It is written again byte for byte, and what reads the message finds it so
/// ([`Part::raw`](crate::Part::raw)).
#[derive(Clone, PartialEq, Eq)]
pub enum Protected {
    /// Signed with S/MIME; everybody can read the text.
    SmimeSigned {
        /// What is signed.
        entity: FileContent,
        /// The CMS signature without the text in it, as DER.
        signature: Vec<u8>,
        /// Its hash.
        hash: Hash,
    },
    /// Encrypted with S/MIME.
    SmimeEncrypted {
        /// The CMS message, as DER.
        data: FileContent,
        /// Whether it is safe against changes (`AuthEnvelopedData`, AES-GCM).
        is_authenticated: bool,
    },
    /// Signed with `OpenPGP`; everybody can read the text.
    PgpSigned {
        /// What is signed.
        entity: FileContent,
        /// The signature with its armour.
        signature: String,
        /// Its hash.
        hash: Hash,
    },
    /// Encrypted with `OpenPGP`.
    PgpEncrypted {
        /// The message with its armour.
        data: FileContent,
    },
}

impl fmt::Debug for Protected {
    /// The kind only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SmimeSigned { .. } => "SmimeSigned",
            Self::SmimeEncrypted { .. } => "SmimeEncrypted",
            Self::PgpSigned { .. } => "PgpSigned",
            Self::PgpEncrypted { .. } => "PgpEncrypted",
        })
    }
}

/// The content type, the encoding and the file name of a part.
fn part_header(kind: &Value, encoding: &str, disposition: Option<&Value>) -> String {
    let mut header = String::new();
    write_field(&mut header, "Content-Type", kind.words());
    write_encoding(&mut header, encoding);
    if let Some(disposition) = disposition {
        write_field(&mut header, "Content-Disposition", disposition.words());
    }
    header.push_str("\r\n");
    header
}

impl Protected {
    /// Whether nobody but its readers can read it.
    #[must_use]
    pub const fn is_encrypted(&self) -> bool {
        match self {
            Self::SmimeSigned { .. } | Self::PgpSigned { .. } => false,
            Self::SmimeEncrypted { .. } | Self::PgpEncrypted { .. } => true,
        }
    }

    /// Refuses what is called encrypted and hasn't the form of it ([`sealed`](super::sealed)).
    pub(super) fn check(&self) -> Result<(), WriteError> {
        match self {
            Self::SmimeSigned { .. } | Self::PgpSigned { .. } => Ok(()),
            Self::SmimeEncrypted {
                data,
                is_authenticated,
            } => data.read(|source| check_smime(source, *is_authenticated)),
            Self::PgpEncrypted { data } => {
                data.read(|source| write_message(source, &mut io::sink()))
            }
        }
    }

    pub(super) fn write(&self, boundary: &str, out: &mut dyn Write) -> Result<(), WriteError> {
        let named = |kind: &str, name: &str| Value::new(kind).with_quoted("name", name);
        let file = |name: &str| Value::new("attachment").with_quoted("filename", name);
        match self {
            Self::SmimeSigned {
                entity,
                signature,
                hash,
            } => {
                let kind = Value::new("multipart/signed")
                    .with_quoted("protocol", "application/pkcs7-signature")
                    .with("micalg", &format!("sha-{}", hash.size()));
                start_signed(&kind, boundary, entity, out)?;
                let header = part_header(
                    &named("application/pkcs7-signature", "smime.p7s"),
                    "base64",
                    Some(&file("smime.p7s")),
                );
                out.write_all(header.as_bytes()).map_err(output)?;
                write_base64(&mut signature.as_slice(), out).map_err(output)?;
                end(boundary, out)
            }
            Self::PgpSigned {
                entity,
                signature,
                hash,
            } => {
                let kind = Value::new("multipart/signed")
                    .with_quoted("protocol", "application/pgp-signature")
                    .with("micalg", &format!("pgp-sha{}", hash.size()));
                start_signed(&kind, boundary, entity, out)?;
                let header = part_header(
                    &named("application/pgp-signature", "signature.asc"),
                    "7bit",
                    Some(&file("signature.asc")),
                );
                out.write_all(header.as_bytes()).map_err(output)?;
                write_armour(&mut signature.as_bytes(), out)?;
                end(boundary, out)
            }
            Self::SmimeEncrypted {
                data,
                is_authenticated,
            } => {
                let kind = if *is_authenticated {
                    "authEnveloped-data"
                } else {
                    "enveloped-data"
                };
                let header = part_header(
                    &named("application/pkcs7-mime", "smime.p7m").with("smime-type", kind),
                    "base64",
                    Some(&file("smime.p7m")),
                );
                out.write_all(header.as_bytes()).map_err(output)?;
                data.read(|source| write_base64(source, out).map_err(output))?;
                out.write_all(b"\r\n").map_err(output)
            }
            Self::PgpEncrypted { data } => {
                let kind = Value::new("multipart/encrypted")
                    .with_quoted("protocol", "application/pgp-encrypted");
                let mut header = String::new();
                write_multipart_header(&mut header, &kind, boundary);
                let version = part_header(&Value::new("application/pgp-encrypted"), "7bit", None);
                let message = part_header(
                    &named("application/octet-stream", "encrypted.asc"),
                    "7bit",
                    Some(&Value::new("inline").with_quoted("filename", "encrypted.asc")),
                );
                write!(
                    out,
                    "{header}--{boundary}\r\n{version}Version: 1\r\n\r\n--{boundary}\r\n{message}"
                )
                .map_err(output)?;
                // Looked at again on its way: the file may be another by now.
                data.read(|source| write_message(source, out))?;
                end(boundary, out)
            }
        }
    }
}

/// Writes the header of a signed multipart, the signed part, and the boundary after it.
fn start_signed(
    kind: &Value,
    boundary: &str,
    entity: &FileContent,
    out: &mut dyn Write,
) -> Result<(), WriteError> {
    let mut header = String::new();
    write_multipart_header(&mut header, kind, boundary);
    write!(out, "{header}--{boundary}\r\n").map_err(output)?;
    entity.read(|source| io::copy(source, out).map(|_| ()).map_err(output))?;
    write!(out, "\r\n--{boundary}\r\n").map_err(output)
}

fn end(boundary: &str, out: &mut dyn Write) -> Result<(), WriteError> {
    write!(out, "\r\n--{boundary}--\r\n").map_err(output)
}

/// Writes an encrypted message of `OpenPGP`, and nothing that isn't one.
fn write_message(source: &mut dyn Read, out: &mut dyn Write) -> Result<(), WriteError> {
    let mut message = PgpMessage::new();
    let mut out = CrlfWriter::new(out);
    let mut buffer = vec![0; 32 * 1024];
    loop {
        let length = super::encode::read_full(source, &mut buffer).map_err(output)?;
        message.take(&buffer[..length])?;
        out.write_all(&buffer[..length]).map_err(output)?;
        if length < buffer.len() {
            return message.end();
        }
    }
}

/// Writes `OpenPGP`'s armour with CRLF: ASCII in short lines, or it is none.
fn write_armour(source: &mut dyn Read, out: &mut dyn Write) -> Result<(), WriteError> {
    let mut out = CrlfWriter::new(out);
    let mut buffer = vec![0; 32 * 1024];
    let mut width = 0;
    loop {
        let length = super::encode::read_full(source, &mut buffer).map_err(output)?;
        for byte in &buffer[..length] {
            width = if *byte == b'\n' { 0 } else { width + 1 };
            let is_text = matches!(byte, b' '..=b'~' | b'\t' | b'\r' | b'\n');
            if !is_text || width > MAX_LINE {
                return Err(WriteError::NotArmoured);
            }
        }
        out.write_all(&buffer[..length]).map_err(output)?;
        if length < buffer.len() {
            return Ok(());
        }
    }
}
