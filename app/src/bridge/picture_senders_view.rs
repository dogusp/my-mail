//! The senders whose pictures are always shown (DESIGN §3.19). Plain Rust, tested without Qt. Names and
//! addresses are what others wrote.

use my_mail_core::{AllowedSender, Command, ReadingCommand, initials};

use super::reading_view::{Notice, Offer};
use super::when::Calendar;

/// From how many on there is a search field.
const MANY: usize = 10;

/// A row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) name: String,
    pub(crate) initials: String,
    pub(crate) address: String,
    pub(crate) when_text: String,
}

/// What the object shows beside the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) empty_text: String,
    pub(crate) can_search: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SendersView {
    senders: Vec<AllowedSender>,
    query: String,
}

impl SendersView {
    pub(crate) fn told(&mut self, senders: &[AllowedSender]) {
        self.senders = senders.to_vec();
        if !self.can_search() {
            // The field is gone, and with it what stood in it.
            self.query.clear();
        }
    }

    pub(crate) fn search(&mut self, text: &str) {
        text.trim().clone_into(&mut self.query);
    }

    fn can_search(&self) -> bool {
        self.senders.len() >= MANY
    }

    fn found(&self) -> impl Iterator<Item = &AllowedSender> {
        let query = self.query.to_lowercase();
        let fits = move |sender: &&AllowedSender| {
            sender.name.as_str().to_lowercase().contains(&query)
                || sender.address.as_str().to_lowercase().contains(&query)
        };
        self.senders.iter().filter(fits)
    }

    pub(crate) fn rows(&self, calendar: &Calendar) -> Vec<Row> {
        self.found()
            .map(|sender| {
                let (name, address) = (sender.name.as_str(), sender.address.as_str());
                let initials = initials(name, address);
                let (name, address) = match name {
                    "" => (address, "No name in the message"),
                    name => (name, address),
                };
                Row {
                    name: name.to_owned(),
                    initials,
                    address: address.to_owned(),
                    when_text: format!("Allowed {}", calendar.since(sender.allowed_at)),
                }
            })
            .collect()
    }

    pub(crate) fn face(&self) -> Face {
        let found = self.found().next().is_some();
        Face {
            state: match (self.senders.is_empty(), found) {
                (true, _) => "none",
                (_, true) => "rows",
                _ => "not-found",
            },
            empty_text: if found || self.senders.is_empty() {
                String::new()
            } else {
                format!("No sender matches “{}”.", self.query)
            },
            can_search: self.can_search(),
        }
    }

    /// Takes the sender in `row` away at once; the command says it to the core.
    pub(crate) fn remove(&mut self, row: i32) -> Option<(Command, Notice)> {
        let address = self
            .found()
            .nth(usize::try_from(row).ok()?)?
            .address
            .clone();
        self.senders.retain(|sender| sender.address != address);
        let undo = Command::Reading(ReadingCommand::UndoBlockSender {
            address: address.clone(),
        });
        let notice = Notice {
            text: format!("Pictures from {} are blocked again", address.as_str()),
            offer: Some(("Undo", Offer::Send(undo))),
            error: false,
            undoable: true,
        };
        let command = Command::Reading(ReadingCommand::BlockSender { address });
        Some((command, notice))
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::Timestamp;
    use my_mail_model::{ClaimedAddress, DisplayName};

    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn sender(name: &str, address: &str) -> AllowedSender {
        AllowedSender {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
            allowed_at: Timestamp::from_unix_millis(NOW - 5 * 86_400_000),
        }
    }

    #[test]
    fn without_any_it_says_how_to_allow_one() {
        let view = SendersView::default();
        assert_eq!(view.face().state, "none");
        assert_eq!(view.face().empty_text, "");
        assert_eq!(view.rows(&calendar(NOW)), [] as [Row; 0]);
    }

    #[test]
    fn a_sender_without_a_name_is_its_address() {
        let mut view = SendersView::default();
        view.told(&[
            sender("Mara Lindqvist", "mara.lindqvist@example.com"),
            sender("", "bookings@example.org"),
        ]);
        let rows = view.rows(&calendar(NOW));
        assert_eq!(rows[0].name, "Mara Lindqvist");
        assert_eq!(rows[0].initials, "ML");
        assert_eq!(rows[0].address, "mara.lindqvist@example.com");
        assert_eq!(rows[0].when_text, "Allowed 12 December");
        assert_eq!(rows[1].name, "bookings@example.org");
        assert_eq!(rows[1].address, "No name in the message");
        assert_eq!(rows[1].initials, "B");
        assert_eq!(view.face().state, "rows");
        assert!(!view.face().can_search);
    }

    #[test]
    fn many_can_be_searched_until_they_are_few() {
        let mut view = SendersView::default();
        let many: Vec<_> = (0..10)
            .map(|at| sender(&format!("Sender {at}"), &format!("s{at}@example.com")))
            .collect();
        view.told(&many);
        assert!(view.face().can_search);
        view.search(" SENDER 3 ");
        assert_eq!(view.rows(&calendar(NOW)).len(), 1);
        view.search("s7@example");
        assert_eq!(view.rows(&calendar(NOW))[0].name, "Sender 7");
        view.search("nobody");
        assert_eq!(view.face().state, "not-found");
        assert_eq!(view.face().empty_text, "No sender matches “nobody”.");
        view.told(&many[1..]);
        assert_eq!(view.face().state, "rows", "the field is gone");
        assert_eq!(view.rows(&calendar(NOW)).len(), 9);
    }

    #[test]
    fn the_one_removed_is_the_one_seen() {
        let mut view = SendersView::default();
        let many: Vec<_> = (0..10)
            .map(|at| sender(&format!("Sender {at}"), &format!("s{at}@example.com")))
            .collect();
        view.told(&many);
        view.search("Sender 3");
        let (command, notice) = view.remove(0).expect("a row");
        let address = ClaimedAddress::new("s3@example.com");
        assert_eq!(
            command,
            Command::Reading(ReadingCommand::BlockSender {
                address: address.clone()
            })
        );
        assert_eq!(
            notice.text,
            "Pictures from s3@example.com are blocked again"
        );
        assert!(notice.undoable);
        let undo = Command::Reading(ReadingCommand::UndoBlockSender { address });
        assert_eq!(notice.offer, Some(("Undo", Offer::Send(undo))));
        assert!(view.rows(&calendar(NOW)).is_empty(), "at once");
        assert_eq!(view.remove(0).map(|_| ()), None);
        assert_eq!(view.remove(-1).map(|_| ()), None);
    }
}
