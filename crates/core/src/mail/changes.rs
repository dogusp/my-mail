//! What changed in the open list between two events, gathered from the engines' notices.

use std::collections::BTreeMap;

use my_mail_model::MessageId;

use super::view::ListChange;

/// The most messages an update names; with more, the interface reads what it shows again, which
/// is then the cheaper thing to do.
pub(super) const MAX_NAMED: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Added,
    Changed,
    Removed,
}

/// The gathered changes.
#[derive(Debug, Default)]
pub(super) struct Changes {
    everything: bool,
    messages: BTreeMap<MessageId, Kind>,
}

impl Changes {
    /// Anything may have changed.
    pub(super) fn everything(&mut self) {
        self.everything = true;
        self.messages.clear();
    }

    /// New messages.
    pub(super) fn added(&mut self, ids: &[MessageId]) {
        self.note(ids, |before| match before {
            // It went and came back between two events: the row the interface has is old.
            Some(Kind::Changed | Kind::Removed) => Kind::Changed,
            Some(Kind::Added) | None => Kind::Added,
        });
    }

    /// Messages written again.
    pub(super) fn changed(&mut self, ids: &[MessageId]) {
        self.note(ids, |before| match before {
            Some(Kind::Added) => Kind::Added,
            _ => Kind::Changed,
        });
    }

    /// Messages gone.
    pub(super) fn removed(&mut self, ids: &[MessageId]) {
        self.note(ids, |_| Kind::Removed);
    }

    fn note(&mut self, ids: &[MessageId], kind: impl Fn(Option<Kind>) -> Kind) {
        if self.everything {
            return;
        }
        for id in ids {
            let now = kind(self.messages.get(id).copied());
            self.messages.insert(*id, now);
        }
        if self.messages.len() > MAX_NAMED {
            self.everything();
        }
    }

    /// Whether nothing was gathered.
    pub(super) fn is_empty(&self) -> bool {
        !self.everything && self.messages.is_empty()
    }

    /// The changes gathered, and none from now on.
    pub(super) fn take(&mut self) -> ListChange {
        let Self {
            everything,
            messages,
        } = std::mem::take(self);
        if everything {
            return ListChange::Everything;
        }
        let of = |wanted: Kind| {
            messages
                .iter()
                .filter(|(_, kind)| **kind == wanted)
                .map(|(id, _)| *id)
                .collect()
        };
        ListChange::Messages {
            added: of(Kind::Added),
            changed: of(Kind::Changed),
            removed: of(Kind::Removed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(raw: impl IntoIterator<Item = i64>) -> Vec<MessageId> {
        raw.into_iter()
            .map(|id| MessageId::from_raw(id).unwrap())
            .collect()
    }

    fn messages(added: &[i64], changed: &[i64], removed: &[i64]) -> ListChange {
        ListChange::Messages {
            added: ids(added.iter().copied()),
            changed: ids(changed.iter().copied()),
            removed: ids(removed.iter().copied()),
        }
    }

    #[test]
    fn the_last_word_on_a_message_counts() {
        let mut changes = Changes::default();
        assert!(changes.is_empty());
        changes.added(&ids([1, 2, 3]));
        changes.changed(&ids([2, 4, 5]));
        changes.removed(&ids([3, 5, 6]));
        changes.added(&ids([6, 4, 1]));
        changes.changed(&ids([5]));
        assert!(!changes.is_empty());
        assert_eq!(changes.take(), messages(&[1, 2], &[4, 5, 6], &[3]));
        assert!(changes.is_empty());
        assert_eq!(changes.take(), messages(&[], &[], &[]));
    }

    #[test]
    fn too_many_messages_are_everything() {
        let most = i64::try_from(MAX_NAMED).unwrap();
        let mut changes = Changes::default();
        changes.added(&ids(1..=most));
        // The same ones again are not more.
        changes.changed(&ids(1..=most));
        assert!(matches!(changes.take(), ListChange::Messages { added, .. }
            if added.len() == MAX_NAMED));
        changes.added(&ids(1..=most));
        changes.removed(&ids([most + 1]));
        changes.added(&ids([7]));
        assert!(!changes.is_empty());
        assert_eq!(changes.take(), ListChange::Everything);
        assert!(changes.is_empty());
    }
}
