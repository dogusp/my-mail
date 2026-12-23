//! The marks of a line of plain text while it is edited. (A formatted text's stand beside its
//! paragraphs, in `app/shims/spelling.cpp`, by the same rules.)

/// A mark: where it starts and how long it is, in UTF-16 units.
pub type Mark = (usize, usize);

/// The marks of `before` in `now`: they move with their words, and one whose word was touched is
/// gone.
#[must_use]
pub fn moved(marks: &[Mark], before: &str, now: &str) -> Vec<Mark> {
    let before: Vec<u16> = before.encode_utf16().collect();
    let now: Vec<u16> = now.encode_utf16().collect();
    let same = |(a, b): &(&u16, &u16)| a == b;
    let head = before.iter().zip(&now).take_while(same).count();
    let rest = before.len().min(now.len()) - head;
    let ends = before.iter().rev().zip(now.iter().rev());
    let tail = ends.take(rest).take_while(same).count();
    let changed_end = before.len() - tail;
    // A letter right before or after a word makes it another word.
    let is_letter = |at: Option<usize>| {
        let unit = at.and_then(|at| now.get(at));
        unit.is_some_and(|unit| char::from_u32(u32::from(*unit)).is_none_or(char::is_alphanumeric))
    };
    marks
        .iter()
        .filter_map(|&(start, length)| {
            let end = start + length;
            if end < head || end == head && !is_letter(Some(end)) {
                return Some((start, length));
            }
            let start = (start.checked_sub(changed_end)?) + now.len() - tail;
            let touches = start == now.len() - tail && is_letter(start.checked_sub(1));
            (!touches).then_some((start, length))
        })
        .collect()
}

/// The marks without the word that `typing` is in or at the end of: it is still being written.
#[must_use]
pub fn written(marks: &[Mark], typing: Option<usize>) -> Vec<Mark> {
    let is_typed = |&(start, length): &Mark| {
        typing.is_some_and(|typing| start < typing && typing <= start + length)
    };
    marks
        .iter()
        .filter(|mark| !is_typed(mark))
        .copied()
        .collect()
}

/// The mark around a place.
#[must_use]
pub fn mark_at(marks: &[Mark], position: usize) -> Option<Mark> {
    let around = |&&(start, length): &&Mark| (start..=start + length).contains(&position);
    marks.iter().find(around).copied()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn marks_move_with_their_words() {
        // teh cat, adn dog
        let marks = [(0, 3), (9, 3)];
        for (now, expected) in [
            ("teh cat, adn dog", &[(0, 3), (9, 3)][..]),
            ("teh big cat, adn dog", &[(0, 3), (13, 3)]),
            ("teh cat, adn dog too", &[(0, 3), (9, 3)]),
            ("Oh teh cat, adn dog", &[(3, 3), (12, 3)]),
            ("teh, adn dog", &[(0, 3), (5, 3)]),
            // Touched: checked again.
            ("the cat, adn dog", &[(9, 3)]),
            ("tehx cat, adn dog", &[(10, 3)]),
            ("xteh cat, adn dog", &[(10, 3)]),
            ("teh cat, and dog", &[(0, 3)]),
            ("teh cat, \u{1f600}adn dog", &[(0, 3)]),
            ("", &[]),
        ] {
            assert_eq!(moved(&marks, "teh cat, adn dog", now), expected, "{now}");
        }
    }

    #[test]
    fn the_word_being_typed_has_no_mark() {
        let marks = [(0, 3), (4, 3)];
        assert_eq!(written(&marks, None), marks);
        assert_eq!(written(&marks, Some(3)), [(4, 3)]);
        assert_eq!(written(&marks, Some(5)), [(0, 3)]);
        assert_eq!(written(&marks, Some(4)), marks, "before it, not in it");
        assert_eq!(mark_at(&marks, 3), Some((0, 3)));
        assert_eq!(mark_at(&marks, 6), Some((4, 3)));
        assert_eq!(mark_at(&marks, 8), None);
    }

    proptest! {
        #[test]
        fn a_mark_stays_on_the_same_word(
            before in "([a-c]{1,3} ){0,5}", now in "([a-c]{1,3} ){0,5}", at in 0_usize..12
        ) {
            let words: Vec<Mark> = crate::words(&before).map(|w| (w.start, w.length)).collect();
            let marks: Vec<Mark> = words.get(at % 5).copied().into_iter().collect();
            for (new, old) in moved(&marks, &before, &now).iter().zip(&marks) {
                prop_assert_eq!(&now[new.0..new.0 + new.1], &before[old.0..old.0 + old.1]);
            }
        }
    }
}
