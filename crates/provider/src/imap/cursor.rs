//! What is remembered of a folder between two looks, as the text of a cursor.
//!
//! The largest part is which messages are known: a server without `QRESYNC` does not say what left, so the lists have to be
//! compared. They are kept as stretches of numbers. A mailbox with thousands of gaps would not fit; then the smallest gaps are
//! closed, and the stretch keeps **how many** of its numbers are known. Numbers are never given out twice, so in what is known
//! messages can only become fewer: as long as the server has as many in the stretch, they are the same ones. When it has fewer, all of the
//! stretch counts as known, and what the server does not have of it is said to be gone, which does no harm for a
//! message that nobody had.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_imap::{ModSeq, Uid, UidSet, UidValidity};

/// The most bytes: their text stays below the store's limit for a cursor (16 KB).
pub(super) const MAX_BYTES: usize = 12_000;
/// The first byte, to tell another form of a later version.
const VERSION: u64 = 1;

/// A stretch of numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stretch {
    first: u32,
    last: u32,
    /// How many of them are known, at least one.
    count: u32,
}

impl Stretch {
    /// Whether every number in it is known. The whole of `u32` never is one: 0 is no number.
    const fn is_full(self) -> bool {
        self.last - self.first + 1 == self.count
    }
}

/// Which messages of a folder are known.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct KnownUids(Vec<Stretch>);

impl KnownUids {
    pub(super) fn of(uids: &UidSet) -> Self {
        Self(
            uids.ranges()
                .iter()
                .map(|&(first, last)| Stretch {
                    first,
                    last,
                    count: last - first + 1,
                })
                .collect(),
        )
    }

    /// The very messages, if they are known one by one.
    pub(super) fn exactly(&self) -> Option<UidSet> {
        self.0
            .iter()
            .all(|stretch| stretch.is_full())
            .then(|| self.all())
    }

    /// Every number of every stretch.
    pub(super) fn all(&self) -> UidSet {
        UidSet::from_ranges(self.0.iter().map(|one| (one.first, one.last)).collect())
    }

    /// The messages, with the help of what the server has now: exactly those of a stretch that lost none, and all numbers of the
    /// others.
    pub(super) fn beside(&self, there: &UidSet) -> UidSet {
        let mut ranges = Vec::new();
        let mut rest = there.ranges();
        for stretch in &self.0 {
            let begin = rest.partition_point(|range| range.1 < stretch.first);
            let end = rest.partition_point(|range| range.0 <= stretch.last);
            let own = rest[begin..end]
                .iter()
                .map(|range| (range.0.max(stretch.first), range.1.min(stretch.last)));
            let count: u64 = own
                .clone()
                .map(|(first, last)| u64::from(last - first) + 1)
                .sum();
            if count == u64::from(stretch.count) {
                ranges.extend(own);
            } else {
                ranges.push((stretch.first, stretch.last));
            }
            // The last one can reach into the next stretch.
            rest = &rest[end.saturating_sub(1).max(begin)..];
        }
        UidSet::from_ranges(ranges)
    }

    /// Closes the smallest gaps until there are at most `most` stretches.
    fn close_gaps(&mut self, most: usize) {
        let gaps = |stretches: &[Stretch]| -> Vec<u32> {
            stretches
                .windows(2)
                .map(|two| two[1].first - two[0].last)
                .collect()
        };
        let too_many = self.0.len().saturating_sub(most.max(1));
        if too_many == 0 {
            return;
        }
        let mut sorted = gaps(&self.0);
        let (_, &mut widest, _) = sorted.select_nth_unstable(too_many - 1);
        // Of those as wide as the widest that has to go, some go, spread over the whole folder: one long stretch would be
        // said to be gone altogether as soon as it lost a message.
        let narrower = sorted.iter().filter(|gap| **gap < widest).count();
        let as_wide = sorted.iter().filter(|gap| **gap == widest).count();
        let go = too_many - narrower;
        let mut met = 0;
        let mut closed: Vec<Stretch> = Vec::with_capacity(most);
        for stretch in std::mem::take(&mut self.0) {
            let gap = closed.last().map(|last| stretch.first - last.last);
            let goes = if gap == Some(widest) {
                met += 1;
                met * go / as_wide > (met - 1) * go / as_wide
            } else {
                gap.is_some_and(|gap| gap < widest)
            };
            match closed.last_mut() {
                Some(last) if goes => {
                    last.last = stretch.last;
                    last.count += stretch.count;
                }
                _ => closed.push(stretch),
            }
        }
        self.0 = closed;
    }

    fn write(&self, out: &mut Vec<u8>) {
        write_number(out, self.0.len() as u64);
        let mut before = 0;
        for stretch in &self.0 {
            let span = stretch.last - stretch.first;
            write_number(out, u64::from(stretch.first - before));
            write_number(out, u64::from(span));
            write_number(out, u64::from(span + 1 - stretch.count));
            before = stretch.last;
        }
    }

    fn read(rest: &mut &[u8]) -> Option<Self> {
        let count = usize::try_from(read_number(rest)?).ok()?;
        // Each takes three bytes at least.
        if count > rest.len() / 3 {
            return None;
        }
        let mut stretches = Vec::with_capacity(count);
        let mut before = 0_u32;
        for _ in 0..count {
            let gap = read_small(rest)?;
            let span = read_small(rest)?;
            let unknown = read_small(rest)?;
            if gap == 0 || unknown > span {
                return None;
            }
            let first = before.checked_add(gap)?;
            let last = first.checked_add(span)?;
            stretches.push(Stretch {
                first,
                last,
                count: span - unknown + 1,
            });
            before = last;
        }
        Some(Self(stretches))
    }
}

/// Where the first words of messages are still missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Previews {
    /// The newest message without them.
    pub(super) up_to: Uid,
    /// How many more get them.
    pub(super) left: u32,
}

/// How far a folder is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) validity: UidValidity,
    pub(super) uid_next: Option<Uid>,
    pub(super) modseq: Option<ModSeq>,
    pub(super) known: KnownUids,
    /// While the folder is read for the first time: the newest message not read yet.
    pub(super) reading: Option<Uid>,
    pub(super) previews: Option<Previews>,
    /// While the flags of all messages are compared: the newest not compared yet.
    pub(super) comparing: Option<Uid>,
}

impl Position {
    /// Whether something is left to do at once.
    pub(super) fn goes_on(&self) -> bool {
        self.reading.is_some() || self.comparing.is_some()
    }

    /// The text of it, with at most `room` bytes in it, which are four thirds as many letters.
    pub(super) fn write(&self, room: usize) -> String {
        let mut known = self.known.clone();
        loop {
            let bytes = self.bytes(&known);
            if bytes.len() <= room {
                return URL_SAFE_NO_PAD.encode(bytes);
            }
            // The rest of it is short, so fewer stretches always end this.
            let most = known.0.len() * room / bytes.len();
            known.close_gaps(most * 19 / 20);
        }
    }

    fn bytes(&self, known: &KnownUids) -> Vec<u8> {
        let uid = |uid: Option<Uid>| uid.map_or(0, |uid| u64::from(uid.get()));
        let mut out = Vec::new();
        for number in [
            VERSION,
            u64::from(self.validity.get()),
            uid(self.uid_next),
            self.modseq.map_or(0, ModSeq::get),
            uid(self.reading),
            uid(self.previews.map(|previews| previews.up_to)),
            self.previews.map_or(0, |previews| u64::from(previews.left)),
            uid(self.comparing),
        ] {
            write_number(&mut out, number);
        }
        known.write(&mut out);
        out
    }

    /// Reads [`Self::write`]; `None` when it is something else, or of another version.
    pub(super) fn read(text: &str) -> Option<Self> {
        let bytes = URL_SAFE_NO_PAD.decode(text).ok()?;
        let mut rest = bytes.as_slice();
        if read_number(&mut rest)? != VERSION {
            return None;
        }
        let validity = UidValidity::new(read_small(&mut rest)?)?;
        let uid_next = Uid::new(read_small(&mut rest)?);
        let modseq = ModSeq::new(read_number(&mut rest)?);
        let reading = Uid::new(read_small(&mut rest)?);
        let up_to = Uid::new(read_small(&mut rest)?);
        let left = read_small(&mut rest)?;
        let comparing = Uid::new(read_small(&mut rest)?);
        let known = KnownUids::read(&mut rest)?;
        rest.is_empty().then_some(Self {
            validity,
            uid_next,
            modseq,
            known,
            reading,
            previews: up_to.map(|up_to| Previews { up_to, left }),
            comparing,
        })
    }
}

/// Seven bits a byte, the lowest first; the highest bit says that more follow.
fn write_number(out: &mut Vec<u8>, mut number: u64) {
    while number > 0x7f {
        out.push(u8::try_from(number & 0x7f).unwrap_or_default() | 0x80);
        number >>= 7;
    }
    out.push(u8::try_from(number).unwrap_or_default());
}

fn read_number(rest: &mut &[u8]) -> Option<u64> {
    let mut number = 0_u64;
    for place in 0..10 {
        let (&byte, after) = rest.split_first()?;
        *rest = after;
        let bits = u64::from(byte & 0x7f);
        let shifted = bits << (7 * place);
        if shifted >> (7 * place) != bits {
            return None;
        }
        number |= shifted;
        if byte & 0x80 == 0 {
            return Some(number);
        }
    }
    None
}

fn read_small(rest: &mut &[u8]) -> Option<u32> {
    read_number(rest)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn uid(number: u32) -> Uid {
        Uid::new(number).unwrap()
    }

    fn position(known: &UidSet) -> Position {
        Position {
            validity: UidValidity::new(7).unwrap(),
            uid_next: Some(uid(u32::MAX)),
            modseq: ModSeq::new(1 << 62),
            known: KnownUids::of(known),
            reading: None,
            previews: Some(Previews {
                up_to: uid(3),
                left: 9,
            }),
            comparing: Some(uid(1)),
        }
    }

    /// Every third message of a large folder is gone: 33,000 gaps.
    fn gaps() -> UidSet {
        (1..=100_000).filter(|n| n % 3 != 0).map(uid).collect()
    }

    #[test]
    fn a_folder_full_of_gaps_fits_and_loses_nothing() {
        let there = gaps();
        let text = position(&there).write(MAX_BYTES);
        assert!(text.len() < 16 * 1024, "{}", text.len());
        // Less room is kept to as well, and what is written there is read.
        for room in [1_400, 9_000] {
            let text = position(&there).write(room);
            assert!(
                text.len() <= (room * 4).div_ceil(3),
                "{room}: {}",
                text.len()
            );
            let known = Position::read(&text).unwrap().known;
            assert!(known.beside(&there).difference(&there).is_empty());
        }
        let known = Position::read(&text).unwrap().known;
        assert_eq!(known.exactly(), None);
        // Nothing left, much came: the very same messages.
        let more = there.union(&UidSet::range(uid(100_001), uid(100_500)));
        assert!(known.beside(&more).difference(&there).is_empty());
        assert_eq!(known.beside(&more).len(), there.len());
        // Some left: those are among what is said to be gone, and little else.
        let left: UidSet = [1, 50_000, 99_998].into_iter().map(uid).collect();
        let now = there.difference(&left);
        let gone = known.beside(&now).difference(&now);
        assert!(left.difference(&gone).is_empty());
        assert!(gone.len() < 300, "{}", gone.len());
        assert!(gone.intersection(&now).is_empty());
    }

    #[test]
    fn what_is_no_cursor_is_none() {
        let good = position(&gaps()).write(MAX_BYTES);
        for bad in [
            "",
            "-",
            "AA",
            "Ag",
            &good[..good.len() - 4],
            &format!("{good}AAAA"),
        ] {
            assert_eq!(Position::read(bad), None);
        }
    }

    fn sets() -> impl Strategy<Value = UidSet> {
        prop::collection::vec((1_u32..5_000, 0_u32..40), 0..60).prop_map(|ranges| {
            UidSet::from_ranges(
                ranges
                    .into_iter()
                    .map(|(first, more)| (first, first + more))
                    .collect(),
            )
        })
    }

    proptest! {
        #[test]
        fn a_small_folder_is_kept_exactly(known in sets()) {
            let position = position(&known);
            let read = Position::read(&position.write(MAX_BYTES)).unwrap();
            prop_assert_eq!(&read, &position);
            prop_assert!(read.known.exactly().unwrap() == known);
        }

        /// Whatever is closed: nobody who left is missed, and nobody who is there is called gone.
        #[test]
        fn closing_gaps_is_harmless(
            known in sets(), left in sets(), came in sets(), most in 1_usize..20
        ) {
            let mut short = KnownUids::of(&known);
            short.close_gaps(most);
            prop_assert!(short.0.len() <= most.max(1));
            // New ones have numbers no message had.
            let next = known.last().map_or(1, |last| last.get() + 1);
            let came: UidSet = came.iter().map(|one| uid(one.get() + next)).collect();
            let now = known.difference(&left).union(&came);
            let gone = short.beside(&now).difference(&now);
            prop_assert!(known.intersection(&left).difference(&gone).is_empty());
            prop_assert!(gone.intersection(&now).is_empty());
            if known.intersection(&left).is_empty() {
                prop_assert!(short.beside(&now) == known);
            }
        }

        #[test]
        fn no_text_makes_it_panic(bytes in prop::collection::vec(any::<u8>(), 0..80)) {
            let _ = Position::read(&URL_SAFE_NO_PAD.encode(bytes));
        }
    }
}
