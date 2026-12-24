//! Message numbers and sets of them.

use std::fmt;
use std::num::NonZeroU32;

use crate::lexer::Malformed;

/// The number of a message in a folder. It means that message for as long as the folder's
/// [`UidValidity`] stays the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Uid(NonZeroU32);

impl Uid {
    /// A UID; 0 is none.
    #[must_use]
    pub const fn new(value: u32) -> Option<Self> {
        match NonZeroU32::new(value) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for Uid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The generation of a folder's UIDs. When it changes, every UID known of that folder is void.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UidValidity(NonZeroU32);

impl UidValidity {
    /// A generation; 0 is none.
    #[must_use]
    pub const fn new(value: u32) -> Option<Self> {
        match NonZeroU32::new(value) {
            Some(value) => Some(Self(value)),
            None => None,
        }
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// A set of UIDs, kept as ranges in order. `1:4294967295` takes eight bytes, so a server cannot make
/// it grow with a few characters.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UidSet {
    /// Ascending, without overlaps or neighbours.
    ranges: Vec<(u32, u32)>,
}

impl UidSet {
    /// The empty set.
    #[must_use]
    pub const fn new() -> Self {
        Self { ranges: Vec::new() }
    }

    /// Every UID from `first` to `last`, whichever is larger.
    #[must_use]
    pub fn range(first: Uid, last: Uid) -> Self {
        let (first, last) = (first.get(), last.get());
        Self {
            ranges: vec![(first.min(last), first.max(last))],
        }
    }

    /// Every UID from `first` on.
    #[must_use]
    pub fn from_on(first: Uid) -> Self {
        Self {
            ranges: vec![(first.get(), u32::MAX)],
        }
    }

    /// The set of these ranges, both ends included, in any order, as [`UidSet::ranges`] gives them. A 0 counts as 1.
    #[must_use]
    pub fn from_ranges(mut ranges: Vec<(u32, u32)>) -> Self {
        for range in &mut ranges {
            *range = (range.0.min(range.1).max(1), range.0.max(range.1).max(1));
        }
        ranges.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
        for (first, last) in ranges {
            match merged.last_mut() {
                Some(previous) if first <= previous.1.saturating_add(1) => {
                    previous.1 = previous.1.max(last);
                }
                _ => merged.push((first, last)),
            }
        }
        Self { ranges: merged }
    }

    /// Whether there is none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// How many UIDs it has.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.ranges
            .iter()
            .map(|(first, last)| u64::from(last - first) + 1)
            .sum()
    }

    /// The ranges, ascending, both ends included.
    #[must_use]
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// The smallest UID.
    #[must_use]
    pub fn first(&self) -> Option<Uid> {
        self.ranges.first().and_then(|range| Uid::new(range.0))
    }

    /// The largest UID.
    #[must_use]
    pub fn last(&self) -> Option<Uid> {
        self.ranges.last().and_then(|range| Uid::new(range.1))
    }

    /// Whether `uid` is one of them.
    #[must_use]
    pub fn contains(&self, uid: Uid) -> bool {
        let uid = uid.get();
        let after = self.ranges.partition_point(|range| range.0 <= uid);
        after > 0 && self.ranges[after - 1].1 >= uid
    }

    /// The UIDs one by one, ascending. A set from a server can stand for four thousand million: check
    /// [`UidSet::len`] first, or go by [`UidSet::ranges`].
    pub fn iter(&self) -> impl Iterator<Item = Uid> + '_ {
        self.ranges
            .iter()
            .flat_map(|(first, last)| *first..=*last)
            .filter_map(Uid::new)
    }

    /// Both sets together.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        let mut ranges = self.ranges.clone();
        ranges.extend_from_slice(&other.ranges);
        Self::from_ranges(ranges)
    }

    /// What is in both.
    #[must_use]
    pub fn intersection(&self, other: &Self) -> Self {
        let (mut a, mut b) = (
            self.ranges.iter().peekable(),
            other.ranges.iter().peekable(),
        );
        let mut ranges = Vec::new();
        while let (Some(left), Some(right)) = (a.peek(), b.peek()) {
            let (first, last) = (left.0.max(right.0), left.1.min(right.1));
            if first <= last {
                ranges.push((first, last));
            }
            if left.1 < right.1 {
                a.next();
            } else {
                b.next();
            }
        }
        Self::from_ranges(ranges)
    }

    /// What is here and not in `other`.
    #[must_use]
    pub fn difference(&self, other: &Self) -> Self {
        let mut ranges = Vec::new();
        let mut others = other.ranges.iter().copied().peekable();
        for &(first, last) in &self.ranges {
            // Counted wider than a UID, so that nothing overflows behind the last one.
            let mut next = u64::from(first);
            while let Some(&(from, to)) = others.peek() {
                if u64::from(to) < next {
                    others.next();
                    continue;
                }
                if from > last {
                    break;
                }
                if u64::from(from) > next {
                    ranges.push((narrow(next), from - 1));
                }
                next = u64::from(to) + 1;
                if to >= last {
                    break;
                }
                others.next();
            }
            if next <= u64::from(last) {
                ranges.push((narrow(next), last));
            }
        }
        Self { ranges }
    }

    /// Splits off the `count` largest UIDs: the newest messages. The first set is those, the second
    /// the rest.
    #[must_use]
    pub fn split_newest(&self, count: u64) -> (Self, Self) {
        let mut newest = Vec::new();
        let mut rest = self.ranges.clone();
        let mut left = count;
        while left > 0
            && let Some((first, last)) = rest.pop()
        {
            let len = u64::from(last - first) + 1;
            if len <= left {
                newest.push((first, last));
                left -= len;
            } else {
                // Smaller than `len`, which fits.
                let cut = last - narrow(left) + 1;
                newest.push((cut, last));
                rest.push((first, cut - 1));
                left = 0;
            }
        }
        newest.reverse();
        (Self { ranges: newest }, Self { ranges: rest })
    }

    /// Portions of at most `count` UIDs whose written form is at most `length` bytes, ascending.
    pub(crate) fn portions(&self, count: u64, length: usize) -> Vec<Self> {
        let count = count.max(1);
        let mut portions = Vec::new();
        let mut current = Vec::new();
        let (mut has, mut written) = (0_u64, 0_usize);
        for &(mut first, last) in &self.ranges {
            loop {
                // A range is at most 21 characters and a comma.
                if has == count || written + 22 > length.max(22) {
                    portions.push(Self {
                        ranges: std::mem::take(&mut current),
                    });
                    (has, written) = (0, 0);
                }
                let len = u64::from(last - first) + 1;
                let taken = len.min(count - has);
                let end = u64::from(first) + taken - 1;
                current.push((first, narrow(end)));
                has += taken;
                written += 22;
                if taken == len {
                    break;
                }
                first = narrow(end + 1);
            }
        }
        if !current.is_empty() {
            portions.push(Self { ranges: current });
        }
        portions
    }
}

/// A number that is known to be at most `u32::MAX`: it lies inside a range of UIDs.
fn narrow(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl From<Uid> for UidSet {
    fn from(uid: Uid) -> Self {
        Self::range(uid, uid)
    }
}

impl FromIterator<Uid> for UidSet {
    fn from_iter<I: IntoIterator<Item = Uid>>(uids: I) -> Self {
        Self::from_ranges(uids.into_iter().map(|uid| (uid.get(), uid.get())).collect())
    }
}

/// As the protocol writes it: `1:3,7`. An open end is written as its number.
impl fmt::Display for UidSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, (first, last)) in self.ranges.iter().enumerate() {
            if index > 0 {
                f.write_str(",")?;
            }
            if first == last {
                write!(f, "{first}")?;
            } else {
                write!(f, "{first}:{last}")?;
            }
        }
        Ok(())
    }
}

impl fmt::Debug for UidSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ranges.len() <= 20 {
            write!(f, "UidSet({self})")
        } else {
            write!(
                f,
                "UidSet({} UIDs in {} ranges)",
                self.len(),
                self.ranges.len()
            )
        }
    }
}

/// The most ranges kept of what one listing or one folder brings: 8 MB. A mailbox needs that many only
/// with a million gaps in it.
const MOST_RANGES: usize = 1_000_000;

/// Collects ranges from many answers in bounded memory.
#[derive(Default)]
pub(crate) struct Ranges {
    raw: Vec<(u32, u32)>,
    overflowed: bool,
}

impl Ranges {
    pub(crate) fn add(&mut self, ranges: &[(u32, u32)]) {
        if self.overflowed {
            return;
        }
        self.raw.extend_from_slice(ranges);
        // Merged only when as many came as may stay, so that each is sorted a few times at most.
        if self.raw.len() > 2 * MOST_RANGES {
            self.raw = UidSet::from_ranges(std::mem::take(&mut self.raw)).ranges;
            if self.raw.len() > MOST_RANGES {
                self.raw = Vec::new();
                self.overflowed = true;
            }
        }
    }

    /// The set; `None` when there was too much to keep.
    pub(crate) fn finish(self) -> Option<UidSet> {
        (!self.overflowed).then(|| UidSet::from_ranges(self.raw))
    }
}

/// UIDs in the order a server wrote them, as `COPYUID` needs it: the first of the one set became the
/// first of the other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UidList {
    ranges: Vec<(u32, u32)>,
}

impl UidList {
    /// How many UIDs.
    pub(crate) fn len(&self) -> u64 {
        self.ranges
            .iter()
            .map(|(first, last)| u64::from(last - first) + 1)
            .sum()
    }

    /// The UIDs in the server's order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = Uid> + '_ {
        self.ranges
            .iter()
            .flat_map(|(first, last)| *first..=*last)
            .filter_map(Uid::new)
    }

    /// The same without an order.
    pub(crate) fn to_set(&self) -> UidSet {
        UidSet::from_ranges(self.ranges.clone())
    }

    /// Reads `1,5:7`. A range written backwards means the same as forwards (RFC 4315).
    pub(crate) fn parse(text: &[u8]) -> Result<Self, Malformed> {
        let mut ranges = Vec::new();
        for part in text.split(|b| *b == b',') {
            let mut ends = part.splitn(2, |b| *b == b':');
            let first = uid(ends.next().unwrap_or_default())?;
            let last = match ends.next() {
                Some(end) => uid(end)?,
                None => first,
            };
            ranges.push((first.min(last), first.max(last)));
        }
        Ok(Self { ranges })
    }
}

fn uid(digits: &[u8]) -> Result<u32, Malformed> {
    crate::lexer::number(digits)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or(Malformed("a message number is out of range"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use proptest::prelude::*;

    use super::*;

    fn set(text: &str) -> UidSet {
        UidList::parse(text.as_bytes()).unwrap().to_set()
    }

    fn uid(value: u32) -> Uid {
        Uid::new(value).unwrap()
    }

    #[test]
    fn sets_are_read_and_written() {
        assert_eq!(set("7,1:3,4,9:8,2").to_string(), "1:4,7:9");
        assert_eq!(set("1:4294967295").len(), 4_294_967_295);
        assert_eq!(set("4294967295,1").to_string(), "1,4294967295");
        for wrong in [
            "",
            "0",
            "1,",
            ",1",
            "1:",
            "*",
            "1:*",
            "4294967296",
            "1:2:3",
            "-1",
            "a",
        ] {
            assert!(UidList::parse(wrong.as_bytes()).is_err(), "{wrong}");
        }
    }

    #[test]
    fn ranges_are_collected_in_bounded_memory() {
        let mut ranges = Ranges::default();
        // The same again and again stays small.
        for _ in 0..5 {
            for n in 0..500 {
                let line: Vec<_> = (0..1000)
                    .map(|k| n * 1000 + k + 1)
                    .map(|n| (n, n))
                    .collect();
                ranges.add(&line);
            }
            assert!(ranges.raw.capacity() <= 5 * MOST_RANGES);
        }
        assert_eq!(ranges.finish().unwrap().ranges(), [(1, 500_000)]);
        let mut ranges = Ranges::default();
        for n in 0..4_000 {
            let line: Vec<_> = (0..1000)
                .map(|k| 2 * (n * 1000 + k) + 1)
                .map(|n| (n, n))
                .collect();
            ranges.add(&line);
            assert!(ranges.raw.capacity() <= 5 * MOST_RANGES);
        }
        assert!(ranges.finish().is_none());
    }

    #[test]
    fn lists_keep_the_order_of_the_server() {
        let list = UidList::parse(b"304,319:320,5").unwrap();
        assert_eq!(
            list.iter().map(Uid::get).collect::<Vec<_>>(),
            [304, 319, 320, 5]
        );
        assert_eq!(list.len(), 4);
    }

    #[test]
    fn the_newest_are_split_off() {
        let (newest, rest) = set("1:10,20:25").split_newest(8);
        assert_eq!(
            (newest.to_string().as_str(), rest.to_string().as_str()),
            ("9:10,20:25", "1:8")
        );
        let (all, none) = set("1:3").split_newest(9);
        assert_eq!((all, none), (set("1:3"), UidSet::new()));
        assert!(set("1:3").split_newest(0).0.is_empty());
        let (one, _) = set("1:4294967295").split_newest(1);
        assert_eq!(one.to_string(), "4294967295");
    }

    #[test]
    fn debug_stays_short() {
        assert_eq!(format!("{:?}", set("1:3")), "UidSet(1:3)");
        let many: UidSet = (1..100).filter_map(|n| Uid::new(n * 2)).collect();
        assert_eq!(format!("{many:?}"), "UidSet(99 UIDs in 99 ranges)");
        assert_eq!(UidSet::from_on(uid(7)).to_string(), "7:4294967295");
        assert_eq!(UidValidity::new(0), None);
    }

    fn some_uids() -> impl Strategy<Value = BTreeSet<u32>> {
        proptest::collection::btree_set(prop_oneof![1_u32..60, u32::MAX - 20..=u32::MAX], 0..40)
    }

    proptest! {
        #[test]
        fn sets_behave_like_sets(a in some_uids(), b in some_uids(), count in 1_u64..20, length in 0_usize..90) {
            let make = |uids: &BTreeSet<u32>| uids.iter().copied().filter_map(Uid::new).collect::<UidSet>();
            let numbers = |set: &UidSet| set.iter().map(Uid::get).collect::<BTreeSet<_>>();
            let (x, y) = (make(&a), make(&b));
            prop_assert_eq!(&numbers(&x), &a);
            prop_assert_eq!(x.len(), a.len() as u64);
            prop_assert_eq!(numbers(&x.union(&y)), a.union(&b).copied().collect::<BTreeSet<_>>());
            prop_assert_eq!(numbers(&x.intersection(&y)), a.intersection(&b).copied().collect::<BTreeSet<_>>());
            prop_assert_eq!(numbers(&x.difference(&y)), a.difference(&b).copied().collect::<BTreeSet<_>>());
            for n in 1..60 { prop_assert_eq!(x.contains(uid(n)), a.contains(&n)); }
            prop_assert_eq!(x.first().map(Uid::get), a.first().copied());
            prop_assert_eq!(x.last().map(Uid::get), a.last().copied());
            if !x.is_empty() { prop_assert_eq!(set(&x.to_string()), x.clone()); }
            let portions = x.portions(count, length);
            let mut together = UidSet::new();
            for portion in &portions {
                prop_assert!(!portion.is_empty() && portion.len() <= count);
                prop_assert!(portion.to_string().len() <= length.max(22));
                together = together.union(portion);
            }
            prop_assert_eq!(portions.iter().map(UidSet::len).sum::<u64>(), x.len());
            prop_assert_eq!(together, x.clone());
            let (newest, rest) = x.split_newest(count);
            prop_assert_eq!(newest.len(), count.min(x.len()));
            prop_assert_eq!(newest.union(&rest), x);
        }
    }
}
