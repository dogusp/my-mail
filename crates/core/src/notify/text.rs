//! What a notification says (`docs/DESIGN.md` §3.6). Pure.
//!
//! Names, subjects and first lines come from whoever sent the mail. They are cleaned for one line
//! when they are read from the server; what a notification server would read as markup is escaped by
//! [`super::server`], which knows whether it reads any.

use my_mail_model::{AccountId, MessageId};

use crate::NotificationContent;

/// The most characters of a message's first line.
const FIRST_LINE: usize = 160;

/// A message to tell of.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct News {
    pub(super) account: AccountId,
    pub(super) message: MessageId,
    /// Who it is from; empty when it does not say.
    pub(super) sender: String,
    pub(super) subject: String,
    pub(super) preview: String,
}

/// A notification's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Text {
    pub(super) title: String,
    pub(super) body: String,
}

/// What is said of `news`, which is not empty. `accounts` are the accounts' names, in the user's
/// order.
pub(super) fn new_mail(
    news: &[News],
    accounts: &[(AccountId, String)],
    content: NotificationContent,
) -> Text {
    if content == NotificationContent::NewMailOnly {
        return Text {
            title: "New mail".to_owned(),
            body: "Open my-mail to read it".to_owned(),
        };
    }
    if let [only] = news {
        return one(only, content);
    }
    let of = |account: AccountId| names(news.iter().filter(move |new| new.account == account));
    let with_mail: Vec<&(AccountId, String)> = accounts
        .iter()
        .filter(|(id, _)| news.iter().any(|new| new.account == *id))
        .collect();
    let body = if with_mail.len() > 1 {
        let line = |(id, name): &&(AccountId, String)| format!("{name}: {}", list(&of(*id), 3));
        with_mail.iter().map(line).collect::<Vec<_>>().join("\n")
    } else {
        list(&names(news.iter()), 4)
    };
    Text {
        title: format!("{} new messages", news.len()),
        body,
    }
}

fn one(new: &News, content: NotificationContent) -> Text {
    let title = sender(new).to_owned();
    if content == NotificationContent::SenderOnly {
        return Text {
            title,
            body: "New message".to_owned(),
        };
    }
    let mut body = if new.subject.is_empty() {
        "(No subject)".to_owned()
    } else {
        new.subject.clone()
    };
    if !new.preview.is_empty() {
        body.push('\n');
        let mut rest = new.preview.chars();
        body.extend(rest.by_ref().take(FIRST_LINE));
        if rest.next().is_some() {
            body.push('…');
        }
    }
    Text { title, body }
}

fn sender(new: &News) -> &str {
    if new.sender.is_empty() {
        "(Unknown sender)"
    } else {
        &new.sender
    }
}

/// The senders, each once, in the order their mail came.
fn names<'a>(news: impl Iterator<Item = &'a News>) -> Vec<&'a str> {
    let mut names = Vec::new();
    for new in news {
        let name = sender(new);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// "Jonas Weber, Priya Raman and Lena Fischer": all of them up to `most`, else one fewer and how
/// many more there are.
fn list(names: &[&str], most: usize) -> String {
    if names.len() > most {
        let shown = most - 1;
        return format!(
            "{} and {} more",
            names[..shown].join(", "),
            names.len() - shown
        );
    }
    match names {
        [] => String::new(),
        [only] => (*only).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What is said of mail that waits in the Outbox because it could not be sent.
pub(super) fn unsent(count: u32) -> Text {
    let (title, body) = if count == 1 {
        (
            "A message couldn't be sent".to_owned(),
            "It is safe in the Outbox.",
        )
    } else {
        (
            format!("{count} messages couldn't be sent"),
            "They are safe in the Outbox.",
        )
    };
    Text {
        title,
        body: body.to_owned(),
    }
}

/// The same text for a server that reads markup in it.
#[cfg(any(not(any(windows, target_os = "macos")), test))] // Only that server reads markup.
pub(super) fn escape_markup(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            c => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn accounts() -> [(AccountId, String); 2] {
        [
            (
                "00000000-0000-4000-8000-000000000001".parse().unwrap(),
                "Work".to_owned(),
            ),
            (
                "00000000-0000-4000-8000-000000000002".parse().unwrap(),
                "Personal".to_owned(),
            ),
        ]
    }

    fn news(account: usize, sender: &str) -> News {
        News {
            account: accounts()[account].0,
            message: MessageId::from_raw(1).unwrap(),
            sender: sender.to_owned(),
            subject: "Budget".to_owned(),
            preview: "Here it is.".to_owned(),
        }
    }

    fn said(news: &[News], content: NotificationContent) -> (String, String) {
        let text = new_mail(news, &accounts(), content);
        (text.title, text.body)
    }

    fn pair(title: &str, body: &str) -> (String, String) {
        (title.to_owned(), body.to_owned())
    }

    #[test]
    fn one_message_says_what_the_setting_allows() {
        use NotificationContent::{Everything, NewMailOnly, SenderOnly};
        let one = [news(0, "Mara Lindqvist")];
        assert_eq!(
            said(&one, Everything),
            pair("Mara Lindqvist", "Budget\nHere it is.")
        );
        assert_eq!(
            said(&one, SenderOnly),
            pair("Mara Lindqvist", "New message")
        );
        let nothing = pair("New mail", "Open my-mail to read it");
        assert_eq!(said(&one, NewMailOnly), nothing);
        assert_eq!(said(&[news(0, "A"), news(1, "B")], NewMailOnly), nothing);

        let mut bare = news(0, "");
        bare.subject.clear();
        bare.preview.clear();
        assert_eq!(
            said(&[bare], Everything),
            pair("(Unknown sender)", "(No subject)")
        );
        let mut long = news(0, "A");
        long.preview = "ö".repeat(FIRST_LINE + 1);
        let (_, body) = said(&[long], Everything);
        assert_eq!(body, format!("Budget\n{}…", "ö".repeat(FIRST_LINE)));
    }

    #[test]
    fn several_messages_name_their_senders() {
        let of = |names: &[&str]| -> Vec<News> { names.iter().map(|name| news(0, name)).collect() };
        for (senders, title, body) in [
            (&["A", "A"][..], "2 new messages", "A"),
            (&["A", "B"], "2 new messages", "A and B"),
            (&["A", "B", "C", "D"], "4 new messages", "A, B, C and D"),
            (
                &["A", "B", "C", "D", "E"],
                "5 new messages",
                "A, B, C and 2 more",
            ),
        ] {
            for content in [
                NotificationContent::Everything,
                NotificationContent::SenderOnly,
            ] {
                assert_eq!(said(&of(senders), content), pair(title, body));
            }
        }
    }

    #[test]
    fn two_accounts_have_a_line_each() {
        let all = [
            news(1, "Travel desk"),
            news(0, "Jonas Weber"),
            news(0, "Priya Raman"),
            news(0, "C"),
            news(0, "D"),
        ];
        assert_eq!(
            said(&all, NotificationContent::Everything),
            pair(
                "5 new messages",
                "Work: Jonas Weber, Priya Raman and 2 more\nPersonal: Travel desk"
            )
        );
    }

    #[test]
    fn unsent_mail_is_counted() {
        assert_eq!(unsent(1).title, "A message couldn't be sent");
        assert_eq!(unsent(1).body, "It is safe in the Outbox.");
        assert_eq!(unsent(3).title, "3 messages couldn't be sent");
    }

    proptest! {
        #[test]
        fn nothing_escaped_is_markup(text in "(\\PC|[<>&]){0,60}") {
            let escaped = escape_markup(&text);
            prop_assert!(!escaped.contains(['<', '>']));
            let back = escaped
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&");
            prop_assert_eq!(back, text);
        }
    }
}
