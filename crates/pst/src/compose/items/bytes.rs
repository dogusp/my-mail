//! Taking packed values off the front of some bytes, little end first.

use crate::ndb::{u16_at, u32_at};

/// What is left of some bytes. Every step says `None` where there is less than it wants.
#[derive(Clone, Copy)]
pub(super) struct Bytes<'a>(pub(super) &'a [u8]);

impl<'a> Bytes<'a> {
    pub(super) fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    pub(super) fn u16(&mut self) -> Option<u16> {
        u16_at(self.take(2)?, 0)
    }

    pub(super) fn u32(&mut self) -> Option<u32> {
        u32_at(self.take(4)?, 0)
    }

    pub(super) fn i32(&mut self) -> Option<i32> {
        self.u32().map(u32::cast_signed)
    }

    /// Bytes whose number stands before them in four bytes.
    pub(super) fn sized(&mut self) -> Option<&'a [u8]> {
        let size = self.u32()?;
        self.take(usize::try_from(size).ok()?)
    }

    /// Numbers of four bytes, and before them how many there are.
    pub(super) fn numbers(&mut self) -> Option<Vec<u32>> {
        let count = usize::try_from(self.u32()?).ok()?;
        let numbers = self.take(count.checked_mul(4)?)?.as_chunks::<4>().0;
        Some(numbers.iter().map(|one| u32::from_le_bytes(*one)).collect())
    }
}
