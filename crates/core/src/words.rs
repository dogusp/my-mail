//! The words of what the interface asks and says about messages and folders, and the names of the
//! category colours (`docs/DESIGN.md` §3.12, §3.13): written once, here, and drawn by the interface.

use my_mail_model::CategoryColour;

use crate::mail::{Question, QuestionKind, SelectionFacts};
use crate::utf16_marks;

/// Outlook's 25 colours as they are laid out: the name in `Theme`, its name, and Outlook's number.
pub const CATEGORY_COLOURS: [(&str, &str, u8); 25] = [
    ("red", "Red", 0),
    ("orange", "Orange", 1),
    ("brown", "Brown", 2),
    ("yellow", "Yellow", 3),
    ("green", "Green", 4),
    ("teal", "Teal", 5),
    ("olive", "Olive", 6),
    ("blue", "Blue", 7),
    ("purple", "Purple", 8),
    ("cranberry", "Cranberry", 9),
    ("steel", "Steel", 10),
    ("grey", "Grey", 12),
    ("black", "Black", 14),
    ("dark-red", "Dark red", 15),
    ("dark-orange", "Dark orange", 16),
    ("dark-brown", "Dark brown", 17),
    ("dark-yellow", "Dark yellow", 18),
    ("dark-green", "Dark green", 19),
    ("dark-teal", "Dark teal", 20),
    ("dark-olive", "Dark olive", 21),
    ("dark-blue", "Dark blue", 22),
    ("dark-purple", "Dark purple", 23),
    ("dark-cranberry", "Dark cranberry", 24),
    ("dark-steel", "Dark steel", 11),
    ("dark-grey", "Dark grey", 13),
];

/// The name of a colour in `Theme`; empty for none.
#[must_use]
pub fn category_colour_id(colour: CategoryColour) -> &'static str {
    CATEGORY_COLOURS
        .iter()
        .find(|(_, _, number)| Some(*number) == colour.number())
        .map_or("", |(name, ..)| name)
}

/// The colour of that name in `Theme`.
#[must_use]
pub fn category_colour(name: &str) -> Option<CategoryColour> {
    let (_, _, number) = CATEGORY_COLOURS.iter().find(|(known, ..)| *known == name)?;
    CategoryColour::preset(*number)
}

/// "1 message", "12 messages".
#[must_use]
pub fn message_count(messages: u32) -> String {
    match messages {
        1 => "1 message".to_owned(),
        messages => format!("{messages} messages"),
    }
}

/// A question about something final: its title, what it means, and what the button does.
#[must_use]
pub fn question_words(question: &Question) -> [String; 3] {
    const FINAL: &str = "This can't be undone.";
    let messages = message_count(question.messages);
    let are = if question.messages == 1 {
        "1 message will be deleted permanently.".to_owned()
    } else {
        format!("{messages} will be deleted permanently.")
    };
    match &question.kind {
        QuestionKind::Messages => [
            format!("Delete {messages} permanently?"),
            FINAL.to_owned(),
            format!("Delete {messages}"),
        ],
        QuestionKind::Empty { folder } => [
            format!("Empty {}?", folder.as_str()),
            format!("{are} {FINAL}"),
            format!("Delete {messages}"),
        ],
        QuestionKind::Folder { folder } => [
            format!("Delete the folder {} permanently?", folder.as_str()),
            match question.messages {
                // Nothing in it was asked about, and nothing keeps mail out until it is gone.
                0 => format!("Mail that arrives in it at the last moment is deleted too. {FINAL}"),
                _ => format!("{are} {FINAL}"),
            },
            "Delete the folder".to_owned(),
        ],
    }
}

/// What is being dragged, when no folder would take it: the subject of one message, or how many.
#[must_use]
pub fn drag_text(selected: &SelectionFacts) -> String {
    match (&selected.subject, selected.messages) {
        (_, 0) => String::new(),
        (Some(subject), 1) if !subject.is_empty() => subject.as_str().to_owned(),
        (_, 1) => "(No subject)".to_owned(),
        (_, messages) => message_count(messages),
    }
}

/// "Move to Projects", over the folder that would take what is dragged, and where its name is marked.
#[must_use]
pub fn drop_text(folder: &str) -> (String, String) {
    const MOVE: &str = "Move to ";
    let text = format!("{MOVE}{folder}");
    let name = MOVE.len()..text.len();
    let marks = utf16_marks(&text, std::slice::from_ref(&name));
    (text, marks)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{FolderName, Subject};

    use super::*;
    use crate::mail::QuestionId;

    #[test]
    fn every_colour_of_outlook_has_its_own_name() {
        let mut numbers: Vec<u8> = CATEGORY_COLOURS
            .iter()
            .map(|(_, _, number)| *number)
            .collect();
        numbers.sort_unstable();
        assert_eq!(numbers, (0..25).collect::<Vec<u8>>());
        for (id, _, number) in CATEGORY_COLOURS {
            let colour = CategoryColour::preset(number).unwrap();
            assert_eq!(category_colour_id(colour), id);
            assert_eq!(category_colour(id), Some(colour));
        }
        assert_eq!(category_colour_id(CategoryColour::NONE), "");
        assert_eq!(category_colour("pink"), None);
    }

    #[test]
    fn a_question_says_what_is_deleted() {
        let ask = |kind, messages| {
            question_words(&Question {
                question: QuestionId(1),
                kind,
                messages,
            })
        };
        assert_eq!(
            ask(QuestionKind::Messages, 23),
            [
                "Delete 23 messages permanently?",
                "This can't be undone.",
                "Delete 23 messages"
            ]
        );
        let folder = FolderName::new("Junk Email");
        let empty = ask(
            QuestionKind::Empty {
                folder: folder.clone(),
            },
            1,
        );
        assert_eq!(empty[0], "Empty Junk Email?");
        assert_eq!(
            empty[1],
            "1 message will be deleted permanently. This can't be undone."
        );
        let gone = |messages| {
            let folder = folder.clone();
            ask(QuestionKind::Folder { folder }, messages)
        };
        assert_eq!(
            gone(0)[1],
            "Mail that arrives in it at the last moment is deleted too. This can't be undone."
        );
        assert!(gone(4)[1].starts_with("4 messages will be deleted permanently."));
        assert_eq!(gone(4)[2], "Delete the folder");
    }

    #[test]
    fn a_drag_says_what_it_carries_and_where_it_goes() {
        let mut selected = SelectionFacts::default();
        assert_eq!(drag_text(&selected), "");
        selected.messages = 1;
        assert_eq!(drag_text(&selected), "(No subject)");
        selected.subject = Some(Subject::new("Budget"));
        assert_eq!(drag_text(&selected), "Budget");
        selected.messages = 12;
        assert_eq!(drag_text(&selected), "12 messages");
        assert_eq!(
            drop_text("Projects"),
            ("Move to Projects".to_owned(), "8+8".to_owned())
        );
    }
}
