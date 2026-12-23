//! What was seen in a source, and what became of it: nothing may vanish without being told.
//!
//! A source says what it *sees* where it sees it, and apart from that what it gives and what it leaves out. At the end
//! the two are compared here, so that a way out that forgets to say something still tells the person that something is
//! missing.

use std::cmp::Ordering;
use std::collections::HashMap;

use my_mail_model::FolderName;

use crate::found::{Account, FolderId, LeftOut, Losses, Question, What};

/// Things of one kind that are named one by one. A folder of photos has thousands; the others are counted.
const MAX_NAMED: usize = 1000;

/// See the module.
#[derive(Default)]
pub(crate) struct Ledger {
    account: Account,
    left_out: Vec<LeftOut>,
    /// The lines of what has no name.
    lines: HashMap<(What, Option<FolderId>, bool), usize>,
    named: HashMap<What, usize>,
    question: Option<Question>,
}

impl Ledger {
    /// So many things are there: messages, and files that are none.
    pub(crate) fn saw(&mut self, count: u64) {
        self.account.seen = self.account.seen.saturating_add(count);
    }

    /// What was seen as one file is a mailbox: its messages count, it does not.
    pub(crate) fn is_mailbox(&mut self) {
        self.account.seen = self.account.seen.saturating_sub(1);
    }

    /// So many messages were handed over.
    pub(crate) fn gave(&mut self, count: u64) {
        self.account.given = self.account.given.saturating_add(count);
    }

    /// Something is not brought in; `None` when nobody knows how much that is. A file has a name and a size.
    pub(crate) fn left_out(
        &mut self,
        what: What,
        count: Option<u64>,
        folder: Option<FolderId>,
        name: Option<(&str, Option<u64>)>,
    ) {
        if what.is_thing() {
            let count = count.unwrap_or(0);
            self.account.left_out = self.account.left_out.saturating_add(count);
        }
        let size = name.and_then(|(_, size)| size);
        let named = self.named.entry(what).or_insert(0);
        let name = name.filter(|_| *named < MAX_NAMED);
        let name = name.map(|(name, _)| FolderName::new(name));
        let left_out = LeftOut {
            what,
            count,
            folder,
            name,
            size,
        };
        if left_out.name.is_some() {
            *named += 1;
            self.left_out.push(left_out);
            return;
        }
        let line = (what, folder, count.is_some());
        let own = self.lines.get(&line).copied();
        if let Some(own) = own.and_then(|at| self.left_out.get_mut(at)) {
            let both = own.count.zip(count);
            own.count = both.map(|(own, count)| own.saturating_add(count));
            let both = own.size.zip(size);
            own.size = both.map(|(own, size)| own.saturating_add(size));
        } else {
            self.lines.insert(line, self.left_out.len());
            self.left_out.push(left_out);
        }
    }

    /// Something has to be asked.
    pub(crate) fn ask(&mut self, question: Question) {
        match &mut self.question {
            Some(own) => own.add(question),
            None => self.question = Some(question),
        }
    }

    /// Whether something became of everything that was seen, and of nothing else.
    #[cfg(test)]
    pub(crate) fn is_even(&self) -> bool {
        self.account.seen == self.account.given + self.account.left_out
    }

    /// Compares what was seen with what became of it.
    pub(crate) fn close(mut self) -> Losses {
        let known = self.account.given.saturating_add(self.account.left_out);
        match self.account.seen.cmp(&known) {
            Ordering::Equal => {}
            Ordering::Greater => {
                let missing = self.account.seen - known;
                tracing::error!(missing, "things in a source were not accounted for");
                self.left_out(What::Rest, Some(missing), None, None);
            }
            Ordering::Less => {
                tracing::error!("more came out of a source than was seen in it");
                self.account.seen = known;
            }
        }
        Losses {
            left_out: self.left_out,
            question: self.question,
            account: self.account,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::AskedLabel;

    #[test]
    fn what_nobody_accounts_for_is_told() {
        let mut ledger = Ledger::default();
        ledger.saw(10);
        ledger.gave(6);
        ledger.left_out(What::Tasks, Some(1), None, None);
        // Folders are no things, and what is not known cannot be counted.
        ledger.left_out(What::Folders, Some(7), None, None);
        ledger.left_out(What::Damaged, None, None, None);
        let losses = ledger.close();
        let account = losses.account;
        assert_eq!((account.seen, account.given, account.left_out), (10, 6, 4));
        let lines = losses.left_out.iter().map(|own| (own.what, own.count));
        assert_eq!(
            lines.collect::<Vec<_>>(),
            [
                (What::Tasks, Some(1)),
                (What::Folders, Some(7)),
                (What::Damaged, None),
                (What::Rest, Some(3)),
            ]
        );
        // The other way round nothing is missing.
        let mut ledger = Ledger::default();
        ledger.gave(2);
        let losses = ledger.close();
        assert!(losses.left_out.is_empty() && losses.account.seen == 2);
    }

    #[test]
    fn a_mailbox_is_no_thing_of_its_own() {
        let mut ledger = Ledger::default();
        ledger.saw(1);
        ledger.is_mailbox();
        ledger.saw(3);
        ledger.gave(3);
        let losses = ledger.close();
        assert!(losses.left_out.is_empty() && losses.account.seen == 3);
    }

    #[test]
    fn what_has_no_name_is_one_line_and_names_have_an_end() {
        let mut ledger = Ledger::default();
        ledger.saw(2006);
        for folder in [None, Some(FolderId(1)), None] {
            ledger.left_out(What::Files, Some(2), folder, None);
            ledger.left_out(What::Files, None, folder, None);
        }
        for index in 0..2000 {
            ledger.left_out(
                What::Files,
                Some(1),
                None,
                Some((&index.to_string(), Some(2))),
            );
        }
        let losses = ledger.close();
        let named = losses.left_out.iter().filter(|own| own.name.is_some());
        assert_eq!(named.count(), 1000);
        let lines = losses.left_out.iter().filter(|own| own.name.is_none());
        let lines = lines.map(|own| (own.folder, own.count));
        assert_eq!(
            lines.collect::<Vec<_>>(),
            [
                (None, Some(1004)),
                (None, None),
                (Some(FolderId(1)), Some(2)),
                (Some(FolderId(1)), None),
            ]
        );
    }

    #[test]
    fn a_label_is_asked_about_once() {
        use crate::found::Means;
        let question = |labels: &[(&str, u64, Option<Means>)], are_all| {
            let labels = labels.iter().map(|(label, count, guess)| AskedLabel {
                label: (*label).to_owned(),
                count: *count,
                guess: *guess,
            });
            Question {
                labels: labels.collect(),
                are_all,
            }
        };
        let mut ledger = Ledger::default();
        ledger.ask(question(&[("a", 3, None), ("b", 2, None)], true));
        ledger.ask(question(
            &[("b", 5, Some(Means::Deleted)), ("c", 1, None)],
            false,
        ));
        let all = question(
            &[
                ("b", 7, Some(Means::Deleted)),
                ("a", 3, None),
                ("c", 1, None),
            ],
            false,
        );
        assert_eq!(ledger.close().question, Some(all));
    }

    #[test]
    fn many_names_of_one_kind_leave_room_for_others() {
        let mut ledger = Ledger::default();
        for what in [What::Files, What::Unreadable] {
            for _ in 0..MAX_NAMED + 3 {
                ledger.saw(1);
                ledger.left_out(what, Some(1), None, Some(("a", Some(2))));
            }
        }
        let losses = ledger.close();
        let named = losses.left_out.iter().filter(|own| own.name.is_some());
        assert_eq!(named.count(), 2 * MAX_NAMED);
        // The others are added up.
        let rest = losses.left_out.iter().filter(|own| own.name.is_none());
        let rest = rest.map(|own| (own.what, own.count, own.size));
        assert_eq!(
            rest.collect::<Vec<_>>(),
            [
                (What::Files, Some(3), Some(6)),
                (What::Unreadable, Some(3), Some(6)),
            ]
        );
    }
}
