//! What a row of the message list says (DESIGN §3.1 "Row anatomy", §5): its words are written here,
//! once, from the core's message.

use my_mail_core::{
    ConversationSummary, FlagStatus, FolderRole, Importance, Mailbox, MessageSummary, Subject,
    initials,
};

use super::when::Calendar;

/// What a row shows. The section comes with the row's place in the list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per mark the row draws
pub(crate) struct Shown {
    pub(crate) sender: String,
    pub(crate) initials: String,
    pub(crate) time: String,
    pub(crate) subject: String,
    pub(crate) preview: String,
    pub(crate) spoken_name: String,
    /// How many messages the row stands for.
    pub(crate) count: u32,
    pub(crate) unread: bool,
    pub(crate) draft: bool,
    /// A draft that the server does not have yet: "On this computer".
    pub(crate) here: bool,
    pub(crate) importance: bool,
    pub(crate) invitation: bool,
    pub(crate) attachments: bool,
    pub(crate) flagged: bool,
    /// Its first category, and how many others it has.
    pub(crate) category: String,
    pub(crate) category_others: i32,
    /// "Due Fri" or "Overdue", for the list of flagged messages.
    pub(crate) due: String,
    pub(crate) overdue: bool,
}

/// What the row of a draft says that is nowhere else yet (DESIGN §3.1).
pub(crate) const HERE: &str = "On this computer";

/// A row of the list: a message, or a conversation as its newest message.
///
/// `role` is the folder's: what was sent, or is still being written, says who it is to. `own` is
/// the address of the account.
pub(crate) fn row(
    message: &MessageSummary,
    conversation: Option<&ConversationSummary>,
    role: Option<FolderRole>,
    own: &str,
    calendar: &Calendar,
) -> Shown {
    let outgoing =
        message.draft || matches!(role, Some(FolderRole::SentItems | FolderRole::Drafts));
    let sender = if outgoing {
        recipients(&message.to, message.to_count)
    } else {
        match conversation {
            Some(all) if all.participants.len() > 1 => participants(&all.participants, own),
            _ => sender(message),
        }
    };
    let face = if outgoing {
        message.to.first()
    } else {
        message.from.as_ref()
    };
    let mut shown = Shown {
        sender,
        initials: face.map_or_else(String::new, letters),
        unread: !message.read,
        flagged: message.flag == FlagStatus::Flagged,
        ..of(message, calendar)
    };
    if let Some(all) = conversation {
        shown.count = all.count.max(1);
        shown.unread = all.unread > 0;
        shown.flagged = all.flagged;
        shown.attachments = all.has_attachments;
        shown.importance = all.high_importance;
    }
    let subject = shown.subject.clone();
    shown.spoken_name = spoken(&shown, Some(&subject));
    shown
}

/// A message under its conversation. `own`: the user wrote it.
pub(crate) fn inside(message: &MessageSummary, own: bool, calendar: &Calendar) -> Shown {
    let mut shown = Shown {
        sender: if own {
            "You".to_owned()
        } else {
            sender(message)
        },
        initials: message.from.as_ref().map_or_else(String::new, letters),
        ..of(message, calendar)
    };
    shown.spoken_name = spoken(&shown, None);
    shown
}

fn of(message: &MessageSummary, calendar: &Calendar) -> Shown {
    let due = message
        .flag_dates
        .filter(|_| message.flag == FlagStatus::Flagged)
        .map(|dates| dates.due);
    Shown {
        // What is snoozed says when it comes back.
        time: message.snoozed_until.map_or_else(
            || calendar.time(message.received_at),
            |until| calendar.ahead_short(until),
        ),
        subject: subject(&message.subject),
        preview: message.preview.as_str().to_owned(),
        count: 1,
        unread: !message.read,
        draft: message.draft,
        here: message.draft_here().is_some(),
        importance: message.importance == Importance::High,
        invitation: message.is_invitation(),
        attachments: message.has_attachments,
        flagged: message.flag == FlagStatus::Flagged,
        due: due.map_or_else(String::new, |day| calendar.due_short(day)),
        overdue: due.is_some_and(|day| calendar.is_past(day)),
        category: message
            .categories
            .first()
            .map_or_else(String::new, ToString::to_string),
        category_others: i32::try_from(message.categories.len().saturating_sub(1)).unwrap_or(0),
        ..Shown::default()
    }
}

pub(crate) fn subject(subject: &Subject) -> String {
    if subject.is_empty() {
        "(No subject)".to_owned()
    } else {
        subject.as_str().to_owned()
    }
}

pub(crate) fn letters(who: &Mailbox) -> String {
    initials(who.name.as_str(), who.address.as_str())
}

fn sender(message: &MessageSummary) -> String {
    from(message.from.as_ref())
}

/// Who it is from, in words.
pub(crate) fn from(who: Option<&Mailbox>) -> String {
    let label = who.map_or("", Mailbox::label);
    if label.is_empty() {
        "(Unknown sender)".to_owned()
    } else {
        label.to_owned()
    }
}

/// "To: Sam Lee, Priya Raman and 4 more".
pub(crate) fn recipients(to: &[Mailbox], count: u32) -> String {
    let names: Vec<&str> = to
        .iter()
        .map(Mailbox::label)
        .filter(|label| !label.is_empty())
        .collect();
    if names.is_empty() {
        return "(No recipients)".to_owned();
    }
    let known = u32::try_from(to.len()).unwrap_or(u32::MAX);
    match count.saturating_sub(known) {
        0 => format!("To: {}", names.join(", ")),
        more => format!("To: {} and {more} more", names.join(", ")),
    }
}

/// "Mara, Jonas, You": people by their first names, in the order they come.
fn participants(people: &[Mailbox], own: &str) -> String {
    let names: Vec<&str> = people
        .iter()
        .map(|who| {
            if who.address.as_str().eq_ignore_ascii_case(own) {
                "You"
            } else {
                first_name(who)
            }
        })
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        "(Unknown sender)".to_owned()
    } else {
        names.join(", ")
    }
}

/// "Mara" of "Mara Lindqvist" and of "Lindqvist, Mara"; an address stays whole.
pub(crate) fn first_name(who: &Mailbox) -> &str {
    let name = who.name.as_str();
    let given = match name.split_once(',') {
        Some((_, given)) if !given.trim().is_empty() => given,
        _ => name,
    };
    given
        .split_whitespace()
        .next()
        .unwrap_or_else(|| who.label())
}

/// The row in one sentence for each thing it says: state, sender, subject, time, then the marks.
pub(crate) fn spoken(shown: &Shown, subject: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if shown.unread {
        parts.push("Unread".to_owned());
    }
    if shown.draft {
        parts.push("Draft".to_owned());
    }
    if shown.here {
        parts.push(HERE.to_owned());
    }
    parts.push(shown.sender.clone());
    parts.extend(subject.map(str::to_owned));
    parts.push(shown.time.clone());
    if shown.count > 1 {
        parts.push(format!("{} messages", shown.count));
    }
    let marks: Vec<&str> = [
        (shown.importance, "high importance"),
        (shown.invitation, "meeting invitation"),
        (shown.attachments, "has attachments"),
        (shown.flagged, "flagged"),
    ]
    .iter()
    .filter_map(|(on, words)| on.then_some(*words))
    .collect();
    if !marks.is_empty() {
        let marks = marks.join(", ");
        let mut letters = marks.chars();
        parts.extend(
            letters
                .next()
                .map(|first| format!("{}{}", first.to_ascii_uppercase(), letters.as_str())),
        );
    }
    if !shown.due.is_empty() {
        parts.push(shown.due.clone());
    }
    if !shown.category.is_empty() {
        parts.push(match shown.category_others {
            0 => shown.category.clone(),
            others => format!("{} and {others} more", shown.category),
        });
    }
    let mut sentence = String::new();
    for part in parts {
        sentence.push_str(&part);
        // A subject brings its own question mark.
        sentence.push_str(if part.ends_with(['.', '!', '?', '…']) {
            " "
        } else {
            ". "
        });
    }
    sentence.truncate(sentence.trim_end().len());
    sentence
}

#[cfg(test)]
pub(crate) mod tests {
    use my_mail_core::{AccountId, Classification, Day, FlagDates, MessageId, Timestamp};
    use my_mail_model::{
        CategoryName, ClaimedAddress, DisplayName, DraftId, MeetingMessage, Preview, ServerId,
        Subject,
    };

    use super::super::mail_data::tests::folder_id;
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    pub(crate) fn who(name: &str, address: &str) -> Mailbox {
        Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
        }
    }

    pub(crate) fn message(id: i64, account: AccountId, back: i64) -> MessageSummary {
        MessageSummary {
            id: MessageId::from_raw(id).expect("a message's id"),
            account,
            folder: folder_id(1),
            server_id: format!("server-{id}").parse::<ServerId>().expect("an id"),
            conversation: None,
            from: Some(who("Priya Raman", "priya@example.com")),
            sender: None,
            to: vec![who("Alex Morgan", "alex@example.com")],
            to_count: 1,
            subject: Subject::new("Q1 planning"),
            preview: Preview::new("Thursday at two"),
            received_at: Timestamp::from_unix_millis(NOW - back),
            sent_at: None,
            read: true,
            draft: false,
            flag: FlagStatus::NotFlagged,
            flag_dates: None,
            categories: Vec::new(),
            importance: Importance::Normal,
            has_attachments: false,
            meeting: None,
            classification: Classification::Focused,
            size: None,
            snoozed_until: None,
            woken_at: None,
        }
    }

    fn plain() -> MessageSummary {
        message(1, AccountId::random(), 120_000)
    }

    fn shown(message: &MessageSummary, role: FolderRole) -> Shown {
        row(
            message,
            None,
            Some(role),
            "alex@example.com",
            &calendar(NOW),
        )
    }

    fn conversation(participants: Vec<Mailbox>) -> ConversationSummary {
        ConversationSummary {
            count: 3,
            unread: 1,
            participants,
            flagged: true,
            has_attachments: false,
            high_importance: false,
        }
    }

    #[test]
    fn a_row_speaks_state_sender_subject_time_and_marks() {
        let mut message = plain();
        message.read = false;
        message.subject = Subject::new("Invitation: Q1 planning");
        message.meeting = Some(MeetingMessage::Request);
        message.has_attachments = true;
        let row = shown(&message, FolderRole::Inbox);
        assert_eq!(
            row.spoken_name,
            "Unread. Priya Raman. Invitation: Q1 planning. 09:58. Meeting invitation, has \
             attachments."
        );
        assert_eq!(row.initials, "PR");
        assert_eq!(row.count, 1);
        assert!(row.unread && row.invitation && row.attachments && !row.flagged);
        // A question keeps its mark.
        message.subject = Subject::new("Lunch?");
        message.meeting = None;
        message.has_attachments = false;
        assert_eq!(
            shown(&message, FolderRole::Inbox).spoken_name,
            "Unread. Priya Raman. Lunch? 09:58."
        );
    }

    #[test]
    fn a_row_says_when_it_is_due_or_back_and_its_categories() {
        let mut one = plain();
        one.categories = ["Travel", "Family"]
            .into_iter()
            .filter_map(CategoryName::new)
            .collect();
        one.flag_dates = Some(FlagDates {
            start: Day::new(2020, 1, 1).unwrap(),
            due: Day::new(2020, 1, 2).unwrap(),
        });
        let row = shown(&one, FolderRole::Inbox);
        assert_eq!((row.category.as_str(), row.category_others), ("Travel", 1));
        assert_eq!((row.due.as_str(), row.overdue), ("", false), "no flag");
        one.flag = FlagStatus::Flagged;
        let row = shown(&one, FolderRole::Inbox);
        assert_eq!((row.due.as_str(), row.overdue), ("Overdue", true));
        assert!(
            row.spoken_name.ends_with("Overdue. Travel and 1 more."),
            "{}",
            row.spoken_name
        );
        one.snoozed_until = Some(Timestamp::from_unix_millis(NOW + 3 * 60 * 60_000));
        assert_eq!(shown(&one, FolderRole::Regular).time, "13:00");
    }

    #[test]
    fn what_is_missing_is_said() {
        let mut message = plain();
        message.subject = Subject::new("");
        message.from = None;
        let row = shown(&message, FolderRole::Inbox);
        assert_eq!(row.sender, "(Unknown sender)");
        assert_eq!(row.subject, "(No subject)");
        assert_eq!(row.initials, "");
        message.from = Some(who("", "news@example.org"));
        let row = shown(&message, FolderRole::Inbox);
        assert_eq!(row.sender, "news@example.org");
        assert_eq!(row.initials, "N");
        message.to.clear();
        assert_eq!(
            shown(&message, FolderRole::Drafts).sender,
            "(No recipients)"
        );
    }

    #[test]
    fn sent_mail_and_drafts_say_who_they_are_to() {
        let mut message = plain();
        message.to = vec![
            who("Sam Lee", "sam@example.org"),
            who("", "team@example.org"),
        ];
        message.to_count = 2;
        let row = shown(&message, FolderRole::SentItems);
        assert_eq!(row.sender, "To: Sam Lee, team@example.org");
        assert_eq!(row.initials, "SL");
        message.to_count = 6;
        message.draft = true;
        // A draft anywhere, also among the flagged.
        let row = shown(&message, FolderRole::Regular);
        assert_eq!(row.sender, "To: Sam Lee, team@example.org and 4 more");
        assert!(row.draft);
        assert!(row.spoken_name.starts_with("Draft. To: Sam Lee"));
    }

    #[test]
    fn a_conversation_names_its_people() {
        let message = plain();
        let row = |people| {
            row(
                &message,
                Some(&conversation(people)),
                Some(FolderRole::Inbox),
                "alex@example.com",
                &calendar(NOW),
            )
        };
        let shown = row(vec![
            who("Lindqvist, Mara", "mara@example.com"),
            who("Jonas Berg", "jonas@example.com"),
            who("Alex Morgan", "ALEX@example.com"),
            who("", "bot@example.org"),
        ]);
        assert_eq!(shown.sender, "Mara, Jonas, You, bot@example.org");
        assert_eq!(shown.count, 3);
        assert!(shown.unread, "one of them is");
        assert!(shown.flagged);
        assert!(shown.spoken_name.contains("3 messages. Flagged."));
        // One person's whole name fits.
        let shown = row(vec![who("Priya Raman", "priya@example.com")]);
        assert_eq!(shown.sender, "Priya Raman");
        assert_eq!(
            row(vec![who("", ""), who("", "")]).sender,
            "(Unknown sender)"
        );
        assert_eq!(row(vec![who("Solo,", ""), who("", "")]).sender, "Solo,");
    }

    #[test]
    fn a_draft_of_this_computer_says_so_until_the_server_has_it() {
        let mut message = plain();
        message.draft = true;
        message.server_id = ServerId::of_draft(DraftId::from_raw(4).unwrap());
        let row = shown(&message, FolderRole::Drafts);
        assert!(row.here);
        assert_eq!(
            row.spoken_name,
            "Draft. On this computer. To: Alex Morgan. Q1 planning. 09:58."
        );
        assert!(inside(&message, true, &calendar(NOW)).here);
        message.server_id = "saved".parse().unwrap();
        let row = shown(&message, FolderRole::Drafts);
        assert!(!row.here);
        assert_eq!(
            row.spoken_name,
            "Draft. To: Alex Morgan. Q1 planning. 09:58."
        );
    }

    #[test]
    fn inside_a_conversation_the_users_own_are_yours() {
        let message = plain();
        let own = inside(&message, true, &calendar(NOW));
        assert_eq!(own.sender, "You");
        assert_eq!(own.spoken_name, "You. 09:58.");
        assert_eq!(
            inside(&message, false, &calendar(NOW)).sender,
            "Priya Raman"
        );
    }
}
