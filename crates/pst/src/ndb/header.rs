//! The header of the file ([MS-PST] 2.2.2.6): its layout, its encoding, and where the two trees begin.

use super::crypt::Crypt;
use super::{Format, crc, u16_at, u32_at, u64_at, wide_at};
use crate::PstError;

/// The bytes of the larger layout.
pub(crate) const SIZE: usize = 564;

/// Where the root page of a tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PageRef {
    pub(crate) bid: u64,
    pub(crate) offset: u64,
}

/// What the header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) format: Format,
    pub(crate) crypt: Crypt,
    /// The working copy of an account (.ost), not a data file.
    pub(crate) is_working_copy: bool,
    /// The size the file should have.
    pub(crate) size: u64,
    pub(crate) nodes: PageRef,
    pub(crate) blocks: PageRef,
    /// It counts up with every change of the header.
    pub(crate) unique: u32,
    /// A checksum of the header is wrong.
    pub(crate) is_doubtful: bool,
}

impl Header {
    /// Reads the first bytes of a file.
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, PstError> {
        if !bytes.starts_with(b"!BDN") {
            return Err(PstError::NotPst);
        }
        let short = || PstError::CutOff;
        let is_working_copy = match bytes.get(8..10).ok_or_else(short)? {
            b"SM" => false,
            b"SO" => true,
            // `AB` is an address book (.pab), and there is no mail in one.
            _ => return Err(PstError::NotPst),
        };
        let format = match u16_at(bytes, 10).ok_or_else(short)? {
            14 | 15 => Format::Ansi,
            36 => Format::Unicode4k,
            37 => return Err(PstError::Protected),
            21.. => Format::Unicode,
            _ => return Err(PstError::Unknown),
        };
        let wide = format.wide();
        // Offsets of dwUnique, ibFileEof, BREFNBT, BREFBBT and bSentinel.
        let (unique, size, nodes, blocks, sentinel) = match format {
            Format::Ansi => (32, 168, 184, 192, 460),
            Format::Unicode | Format::Unicode4k => (40, 184, 216, 232, 512),
        };
        let place = |at: usize| {
            Some(PageRef {
                bid: wide_at(bytes, at, wide)?,
                offset: wide_at(bytes, at + wide, wide)?,
            })
        };
        let crypt = match *bytes.get(sentinel + 1).ok_or_else(short)? {
            0 => Crypt::None,
            1 => Crypt::Permute,
            2 => Crypt::Cyclic,
            0x10 => return Err(PstError::Protected),
            _ => return Err(PstError::Unknown),
        };
        let checked = |at: usize, length: usize| {
            bytes.get(8..8 + length).map(crc::crc32) == u32_at(bytes, at)
        };
        let mut is_doubtful = !checked(4, 471) || bytes.get(sentinel) != Some(&0x80);
        if format != Format::Ansi {
            is_doubtful |= !checked(524, 516);
        }
        Ok(Self {
            format,
            crypt,
            is_working_copy,
            size: if wide == 4 {
                u32_at(bytes, size).map(u64::from)
            } else {
                u64_at(bytes, size)
            }
            .ok_or_else(short)?,
            nodes: place(nodes).ok_or_else(short)?,
            blocks: place(blocks).ok_or_else(short)?,
            unique: u32_at(bytes, unique).ok_or_else(short)?,
            is_doubtful,
        })
    }
}
