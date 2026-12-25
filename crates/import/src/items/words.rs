//! What a loss is called, in the words of `docs/DESIGN.md` §3.43. They are here because the list that is saved needs them as well as the
//! interface.

use super::{ItemLoss, ItemLossKind};

/// So much of a name stands in a sentence. A file can say anything.
const MOST_NAME: usize = 80;

impl ItemLoss {
    /// The sentence for it, beside the title of the event or the name of the contact. It can hold the name of a person: it is for the
    /// user's eyes and not for a log.
    #[must_use]
    pub fn words(&self) -> String {
        match self.kind {
            ItemLossKind::End => "the end is missing".to_owned(),
            ItemLossKind::Lines(1) => "1 line couldn't be read".to_owned(),
            ItemLossKind::Lines(count) => format!("{} lines couldn't be read", grouped(count)),
            ItemLossKind::Organizer => match self.name.as_deref().map(one_line) {
                Some(name) if !name.is_empty() => {
                    format!("the file has no address for {name}, so you can't answer this meeting")
                }
                _ => "the file doesn't say who organizes this meeting, so you can't answer it"
                    .to_owned(),
            },
            ItemLossKind::MailReminder(1) => "1 reminder by mail was left out".to_owned(),
            ItemLossKind::MailReminder(count) => {
                format!("{} reminders by mail were left out", grouped(count))
            }
            ItemLossKind::OlderCopy(1) => "1 older copy of it was left out".to_owned(),
            ItemLossKind::OlderCopy(count) => {
                format!("{} older copies of it were left out", grouped(count))
            }
            ItemLossKind::Zone => "its time zone couldn't be read, check the time".to_owned(),
        }
    }
}

impl ItemLossKind {
    /// Whether nothing is missing for it: it stands under "Not missing, only noticed".
    #[must_use]
    pub const fn is_only_noticed(self) -> bool {
        matches!(self, Self::OlderCopy(_))
    }
}

/// A name as it can stand in a sentence: on one line, not endless, and without signs that turn the rest of the line around.
fn one_line(name: &str) -> String {
    let is_turn = |sign: char| matches!(sign, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let name: String = (name.chars().filter(|sign| !is_turn(*sign)))
        .map(|sign| if sign.is_control() { ' ' } else { sign })
        .collect();
    let mut words = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = words.char_indices().nth(MOST_NAME) {
        words.truncate(end);
        words = words.trim_end().to_owned() + "…";
    }
    words
}

/// `1,204`.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(kind: ItemLossKind, name: Option<&str>) -> String {
        let name = name.map(str::to_owned);
        ItemLoss { kind, name }.words()
    }

    #[test]
    fn each_loss_has_its_words() {
        use ItemLossKind::{End, Lines, MailReminder, OlderCopy, Organizer, Zone};
        for (kind, words) in [
            (End, "the end is missing"),
            (Lines(1), "1 line couldn't be read"),
            (Lines(3), "3 lines couldn't be read"),
            (Lines(1_234_567), "1,234,567 lines couldn't be read"),
            (
                Organizer,
                "the file doesn't say who organizes this meeting, so you can't answer it",
            ),
            (MailReminder(1), "1 reminder by mail was left out"),
            (MailReminder(2), "2 reminders by mail were left out"),
            (OlderCopy(1), "1 older copy of it was left out"),
            (OlderCopy(3), "3 older copies of it were left out"),
            (Zone, "its time zone couldn't be read, check the time"),
        ] {
            assert_eq!(of(kind, None), words);
            assert_eq!(kind.is_only_noticed(), matches!(kind, OlderCopy(_)));
        }
    }

    #[test]
    fn the_organizer_is_named_where_the_file_does() {
        let named = |name: &str| of(ItemLossKind::Organizer, Some(name));
        let with = |name: &str| {
            format!("the file has no address for {name}, so you can't answer this meeting")
        };
        assert_eq!(named("Priya Shah"), with("Priya Shah"));
        // Nothing in a name changes the sentence around it.
        assert_eq!(named(" Priya\r\n\tShah\u{202e} "), with("Priya Shah"));
        assert_eq!(named(&"é".repeat(80)), with(&"é".repeat(80)));
        assert_eq!(named(&"é".repeat(81)), with(&("é".repeat(80) + "…")));
        // One that shows nothing is none.
        assert_eq!(named("\u{202e} \n"), of(ItemLossKind::Organizer, None));
    }
}
