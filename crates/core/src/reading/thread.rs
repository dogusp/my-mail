//! A long conversation: which of its messages are on the screen, and what is said of the others.
//!
//! From ten messages on, the read ones in the middle fold into one line, so that the new ones and the
//! first are both in view: those that are not read, the last two that are, and the very first stay.

use std::collections::HashSet;

use my_mail_model::{Mailbox, MessageId};
use my_mail_store::ConversationPart;

use super::view::Folded;

/// From how many messages on a conversation folds.
const FOLDS_FROM: usize = 10;

/// How many read messages stay in view below the newest.
const LAST_READ: usize = 2;

/// The fewest messages one line stands for: for a single one it would save nothing.
const FEWEST: usize = 2;

/// How many messages are unfolded at a time, and the most unread ones that open by themselves.
pub(super) const AT_A_TIME: usize = 100;

/// How many people are named.
const NAMED: usize = 3;

/// The messages in view when the conversation is opened. `parts` has all of it, the newest first.
pub(super) fn in_view(parts: &[ConversationPart]) -> HashSet<MessageId> {
    if parts.len() < FOLDS_FROM {
        return parts.iter().map(|part| part.id).collect();
    }
    let unread = parts.iter().filter(|part| !part.read).take(AT_A_TIME);
    // The newest is open whether it is read or not.
    let read = parts.iter().skip(1).filter(|part| part.read);
    let ends = parts.first().into_iter().chain(parts.last());
    let mut seen: HashSet<MessageId> = unread
        .chain(read.take(LAST_READ))
        .chain(ends)
        .map(|part| part.id)
        .collect();
    for (_, run) in runs(parts, &seen) {
        if run.len() < FEWEST {
            seen.extend(run.iter().map(|part| part.id));
        }
    }
    seen
}

/// The messages that are out of view, run by run, each with the row it stands before.
fn runs<'a>(
    parts: &'a [ConversationPart],
    seen: &HashSet<MessageId>,
) -> Vec<(usize, &'a [ConversationPart])> {
    let mut row = 0;
    let mut runs = Vec::new();
    for run in parts.chunk_by(|a, b| seen.contains(&a.id) == seen.contains(&b.id)) {
        if run.first().is_some_and(|part| seen.contains(&part.id)) {
            row += run.len();
        } else {
            runs.push((row, run));
        }
    }
    runs
}

/// The lines that stand for what is out of view.
pub(super) fn folded(parts: &[ConversationPart], seen: &HashSet<MessageId>) -> Vec<Folded> {
    runs(parts, seen)
        .into_iter()
        .filter_map(|(position, run)| {
            Some(Folded {
                position,
                count: count(run.iter()),
                from: run.iter().map(|part| part.received_at).min()?,
                until: run.iter().map(|part| part.received_at).max()?,
                not_here: count(run.iter().filter(|part| !part.kept)),
            })
        })
        .collect()
}

/// The messages that come into view when the line before row `position` is pressed.
pub(super) fn more(
    parts: &[ConversationPart],
    seen: &HashSet<MessageId>,
    position: usize,
) -> Vec<MessageId> {
    let runs = runs(parts, seen);
    let run = runs.into_iter().find(|(row, _)| *row == position);
    run.map_or_else(Vec::new, |(_, run)| {
        run.iter().take(AT_A_TIME).map(|part| part.id).collect()
    })
}

/// Who wrote in it besides the user, the latest first: the first few, and how many more there are.
pub(super) fn people(parts: &[ConversationPart], own: &[String]) -> (Vec<Mailbox>, u32) {
    let mut keys = HashSet::new();
    let mut people: Vec<&Mailbox> = parts
        .iter()
        .filter_map(|part| part.from.as_ref())
        .filter(|from| {
            let key = from.address.key();
            !own.contains(&key) && keys.insert(key)
        })
        .collect();
    let more = count(people.iter().skip(NAMED));
    people.truncate(NAMED);
    (people.into_iter().cloned().collect(), more)
}

/// How many are not read.
pub(super) fn unread(parts: &[ConversationPart]) -> u32 {
    count(parts.iter().filter(|part| !part.read))
}

pub(super) fn count(items: impl Iterator) -> u32 {
    u32::try_from(items.count()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{ClaimedAddress, DisplayName, Timestamp};
    use proptest::prelude::*;

    use super::*;

    fn id(n: usize) -> MessageId {
        MessageId::from_raw(i64::try_from(n).unwrap() + 1).unwrap()
    }

    /// The newest first; `true` is read. Odd ones are not kept here.
    fn conversation(read: &[bool]) -> Vec<ConversationPart> {
        let len = read.len();
        let part = |(n, read): (usize, &bool)| ConversationPart {
            id: id(n),
            received_at: Timestamp::from_unix_millis(i64::try_from(len - n).unwrap()),
            read: *read,
            kept: n % 2 == 0,
            from: Some(Mailbox {
                name: DisplayName::new(&format!("P{}", n % 5)),
                address: ClaimedAddress::new(&format!("p{}@example.com", n % 5)),
            }),
        };
        read.iter().enumerate().map(part).collect()
    }

    fn rows(parts: &[ConversationPart], seen: &HashSet<MessageId>) -> Vec<usize> {
        let seen_rows = parts.iter().enumerate();
        let seen_rows = seen_rows.filter(|(_, part)| seen.contains(&part.id));
        seen_rows.map(|(row, _)| row).collect()
    }

    fn millis(folded: &Folded) -> (i64, i64) {
        (folded.from.unix_millis(), folded.until.unix_millis())
    }

    #[test]
    fn nine_messages_are_all_in_view() {
        let parts = conversation(&[true; 9]);
        let seen = in_view(&parts);
        assert_eq!(seen.len(), 9);
        assert_eq!(folded(&parts, &seen), []);
    }

    #[test]
    fn a_read_conversation_folds_in_its_middle() {
        let parts = conversation(&[true; 24]);
        let seen = in_view(&parts);
        assert_eq!(rows(&parts, &seen), [0, 1, 2, 23]);
        let lines = folded(&parts, &seen);
        let [line] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert_eq!((line.position, line.count, line.not_here), (3, 20, 10));
        assert_eq!(millis(line), (2, 21));
    }

    #[test]
    fn what_is_not_read_stays_wherever_it_is() {
        let mut read = [true; 20];
        for unread in [0, 1, 10] {
            read[unread] = false;
        }
        let parts = conversation(&read);
        let seen = in_view(&parts);
        assert_eq!(rows(&parts, &seen), [0, 1, 2, 3, 10, 19]);
        let lines: Vec<_> = folded(&parts, &seen)
            .iter()
            .map(|line| (line.position, line.count))
            .collect();
        assert_eq!(lines, [(4, 6), (5, 8)]);
        assert_eq!(unread(&parts), 3);
    }

    #[test]
    fn a_line_never_stands_for_one_message() {
        let mut read = [true; 10];
        read[4] = false;
        let parts = conversation(&read);
        // Only row 3 would be between the read ones and the unread one.
        assert_eq!(rows(&parts, &in_view(&parts)), [0, 1, 2, 3, 4, 9]);
    }

    #[test]
    fn a_line_opens_a_hundred_at_a_time() {
        let parts = conversation(&[true; 250]);
        let mut seen = in_view(&parts);
        assert_eq!(more(&parts, &seen, 1), []);
        for left in [146, 46] {
            let position = folded(&parts, &seen)[0].position;
            seen.extend(more(&parts, &seen, position));
            assert_eq!(folded(&parts, &seen)[0].count, left);
        }
        let position = folded(&parts, &seen)[0].position;
        seen.extend(more(&parts, &seen, position));
        assert_eq!(folded(&parts, &seen), []);
    }

    #[test]
    fn people_are_named_once_and_never_the_user() {
        let parts = conversation(&[true; 12]);
        let (found, more) = people(&parts, &["p1@example.com".to_owned()]);
        let names: Vec<_> = found.iter().map(|person| person.name.as_str()).collect();
        assert_eq!((names, more), (vec!["P0", "P2", "P3"], 1));
        assert_eq!(people(&[], &[]), (Vec::new(), 0));
    }

    proptest! {
        #[test]
        fn every_message_is_in_view_or_counted(
            read in proptest::collection::vec(any::<bool>(), 0..300),
        ) {
            let parts = conversation(&read);
            let mut seen = in_view(&parts);
            loop {
                let lines = folded(&parts, &seen);
                let hidden: u32 = lines.iter().map(|line| line.count).sum();
                prop_assert_eq!(hidden as usize + seen.len(), parts.len());
                let Some(line) = lines.first() else { break };
                let new = more(&parts, &seen, line.position);
                prop_assert!(!new.is_empty());
                seen.extend(new);
            }
        }
    }
}
