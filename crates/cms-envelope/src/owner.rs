//! Whose entry is looked for.

use crate::Refused;
use crate::der::{self, INTEGER, OCTETS, OID, Reader, SEQUENCE, context};
use crate::purposes::value;

const KEY_ID: &[u8] = &[0x55, 0x1d, 0x0e];

/// What names a certificate in an encrypted message: who issued it and its number, or the name of its key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub(crate) issuer: Vec<u8>,
    pub(crate) serial: Vec<u8>,
    pub(crate) key_id: Option<Vec<u8>>,
}

impl Owner {
    /// Reads it from the certificate of a private key we have (DER). Nothing about it is judged.
    ///
    /// # Errors
    /// [`Refused::Damaged`] if this is no certificate.
    pub fn of_certificate(certificate: &[u8]) -> Result<Self, Refused> {
        let fields = Fields::read(certificate)?;
        let key_id = extensions(certificate)?
            .into_iter()
            .find(|(name, _)| *name == KEY_ID)
            .map(|(_, value)| Ok::<_, Refused>(Reader::new(value).expect(OCTETS)?.body.to_vec()))
            .transpose()?;
        Ok(Self {
            issuer: fields.issuer.to_vec(),
            serial: fields.serial.to_vec(),
            key_id,
        })
    }

    /// Who issued it and its number, as a message names it.
    pub(crate) fn name(&self) -> Vec<u8> {
        der::write(
            SEQUENCE,
            &[&self.issuer, &der::write(INTEGER, &[&self.serial])],
        )
    }
}

pub(crate) struct Fields<'a> {
    serial: &'a [u8],
    pub(crate) issuer: &'a [u8],
    /// What comes after both.
    pub(crate) rest: Reader<'a>,
}

impl<'a> Fields<'a> {
    pub(crate) fn read(certificate: &'a [u8]) -> Result<Self, Refused> {
        let mut reader = Reader::new(certificate);
        let mut outer = reader.expect(SEQUENCE)?.inside();
        reader.end()?;
        let mut fields = outer.expect(SEQUENCE)?.inside();
        fields.maybe(context(0))?;
        let serial = fields.expect(INTEGER)?.body;
        fields.expect(SEQUENCE)?;
        Ok(Self {
            serial,
            issuer: fields.expect(SEQUENCE)?.whole,
            rest: fields,
        })
    }
}

/// The name of an extension, and what is in it.
type Extension<'a> = (&'a [u8], &'a [u8]);

/// Every extension of a certificate.
pub(crate) fn extensions(certificate: &[u8]) -> Result<Vec<Extension<'_>>, Refused> {
    // Its time, its owner, its key, and two names of long ago.
    let mut fields = Fields::read(certificate)?.rest;
    let mut found = Vec::new();
    while let Some(field) = fields.next()? {
        if !field.is(context(3)) {
            continue;
        }
        let mut list = field.inside().expect(SEQUENCE)?.inside();
        while let Some(extension) = list.next()? {
            let mut parts = extension.inside();
            let name = parts.expect(OID)?.body;
            found.push((name, value(parts)?));
        }
    }
    Ok(found)
}
