//! What a notification says (`docs/DESIGN.md` §3.6). Pure.
//!
//! Names, subjects and first lines come from whoever sent the mail. They are cleaned for one line
//! when they are read from the server; what a notification server would read as markup is escaped by
//! [`super::server`], which knows whether it reads any.

use my_mail_model::{AccountId, Day, MessageId};

use crate::NotificationContent;
use crate::agenda::Countdown;
use crate::calendar::Ringing;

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

/// What is said of the reminders that are left when more came at once than are told of one by one. It says nothing of any of them, and is
/// the same whatever notifications may show.
pub(super) fn more_reminders(count: usize) -> Text {
    Text {
        title: if count == 1 {
            "1 more reminder".to_owned()
        } else {
            format!("{count} more reminders")
        },
        body: String::new(),
    }
}

/// How the desktop writes times and days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Writes {
    pub(super) twelve_hours: bool,
    pub(super) month_first: bool,
}

impl Writes {
    fn time(self, minute: u16) -> String {
        let (hour, minute) = (minute / 60 % 24, minute % 60);
        if !self.twelve_hours {
            return format!("{hour:02}:{minute:02}");
        }
        let half = if hour < 12 { "AM" } else { "PM" };
        let hour = if hour % 12 == 0 { 12 } else { hour % 12 };
        format!("{hour}:{minute:02} {half}")
    }

    fn day(self, day: Day) -> String {
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        let (_, month, date) = day.date();
        let month = MONTHS.get(usize::from(month).saturating_sub(1)).copied();
        let month = month.unwrap_or_default();
        if self.month_first {
            format!("{month} {date}")
        } else {
            format!("{date} {month}")
        }
    }
}

/// What is said of an event the user is reminded of. Whoever wants nobody to read a subject on their screen wants the same of a title: then
/// it only says that something is to come.
pub(super) fn reminder(event: &Ringing, content: NotificationContent, writes: Writes) -> Text {
    if content != NotificationContent::Everything {
        let title = match event.countdown {
            Some(Countdown::StartsIn(1)) => "An event starts in 1 minute".to_owned(),
            Some(Countdown::StartsIn(minutes)) => format!("An event starts in {minutes} minutes"),
            Some(Countdown::EndsIn(_) | Countdown::EndsAt | Countdown::Over) => {
                "An event has started".to_owned()
            }
            Some(Countdown::StartsAt) | None => "Reminder of an event".to_owned(),
        };
        return Text {
            title,
            body: "Open my-mail to see it".to_owned(),
        };
    }
    let title = if event.title.is_empty() {
        "(No title)".to_owned()
    } else {
        event.title.clone()
    };
    let day = match event.days_ahead {
        ..=0 => None,
        1 => Some("Tomorrow".to_owned()),
        _ => Some(writes.day(event.day)),
    };
    let has_begun = matches!(
        event.countdown,
        Some(Countdown::EndsIn(_) | Countdown::EndsAt | Countdown::Over)
    );
    let time = match event.minutes {
        None => "All day".to_owned(),
        Some((_, until)) if has_begun => format!("Now, until {}", writes.time(until)),
        Some((from, until)) if from == until => writes.time(from),
        Some((from, until)) => format!("{}–{}", writes.time(from), writes.time(until)),
    };
    let when = match (day, event.minutes) {
        (None, _) => time,
        (Some(day), None) => format!("{day} · {time}"),
        (Some(day), Some(_)) => format!("{day} {time}"),
    };
    let soon = match event.countdown {
        Some(Countdown::StartsIn(minutes)) => Some(format!("in {minutes} min")),
        _ => None,
    };
    let is_online = event.is_online || event.place.online.is_some();
    let place = match (event.place.room.as_str(), is_online) {
        ("", false) => None,
        ("", true) => Some("Online".to_owned()),
        (room, false) => Some(room.to_owned()),
        (room, true) => Some(format!("{room} and online")),
    };
    let parts: Vec<String> = [Some(when), soon, place].into_iter().flatten().collect();
    Text {
        title,
        body: parts.join(" · "),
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
    use crate::agenda::Place;
    use crate::calendar::Key;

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

    #[test]
    fn how_many_reminders_are_left() {
        for (count, title) in [(1, "1 more reminder"), (5, "5 more reminders")] {
            let text = more_reminders(count);
            assert_eq!((text.title.as_str(), text.body.as_str()), (title, ""));
        }
    }

    fn stand_up(countdown: Option<Countdown>) -> Ringing {
        Ringing {
            key: Key::Draft(1),
            title: "Platform stand-up".to_owned(),
            place: Place::default(),
            is_online: true,
            can_join: true,
            day: Day::new(2026, 12, 18).unwrap(),
            days_ahead: 0,
            minutes: Some((600, 615)),
            countdown,
        }
    }

    #[test]
    fn a_reminder_says_when_and_where() {
        let says = |event: &Ringing| {
            let text = reminder(event, NotificationContent::Everything, Writes::default());
            assert_eq!(text.title, "Platform stand-up");
            text.body
        };
        let soon = stand_up(Some(Countdown::StartsIn(15)));
        assert_eq!(says(&soon), "10:00–10:15 · in 15 min · Online");
        let mut room = stand_up(Some(Countdown::StartsAt));
        "Room 4".clone_into(&mut room.place.room);
        assert_eq!(says(&room), "10:00–10:15 · Room 4 and online");
        (room.is_online, room.days_ahead) = (false, 1);
        assert_eq!(says(&room), "Tomorrow 10:00–10:15 · Room 4");
        room.place.room.clear();
        (room.days_ahead, room.minutes) = (7, Some((600, 600)));
        assert_eq!(says(&room), "18 December 10:00");
        let begun = stand_up(Some(Countdown::EndsIn(9)));
        assert_eq!(says(&begun), "Now, until 10:15 · Online");
        let mut whole = stand_up(None);
        (whole.is_online, whole.minutes) = (false, None);
        assert_eq!(says(&whole), "All day");
        whole.days_ahead = 1;
        assert_eq!(says(&whole), "Tomorrow · All day");
        whole.title.clear();
        let text = reminder(&whole, NotificationContent::Everything, Writes::default());
        assert_eq!(text.title, "(No title)");
        assert!(!format!("{soon:?}").contains("stand-up"));
    }

    #[test]
    fn a_reminder_is_written_as_the_desktop_writes() {
        let american = Writes {
            twelve_hours: true,
            month_first: true,
        };
        let mut event = stand_up(Some(Countdown::StartsAt));
        (event.days_ahead, event.is_online) = (7, false);
        for (minutes, body) in [
            ((600, 615), "December 18 10:00 AM–10:15 AM"),
            ((0, 720), "December 18 12:00 AM–12:00 PM"),
            ((780, 0), "December 18 1:00 PM–12:00 AM"),
        ] {
            event.minutes = Some(minutes);
            let text = reminder(&event, NotificationContent::Everything, american);
            assert_eq!(text.body, body);
        }
    }

    #[test]
    fn a_shared_screen_shows_no_title() {
        for content in [
            NotificationContent::SenderOnly,
            NotificationContent::NewMailOnly,
        ] {
            for (countdown, title) in [
                (
                    Some(Countdown::StartsIn(15)),
                    "An event starts in 15 minutes",
                ),
                (Some(Countdown::StartsIn(1)), "An event starts in 1 minute"),
                (Some(Countdown::StartsAt), "Reminder of an event"),
                (Some(Countdown::EndsAt), "An event has started"),
                (None, "Reminder of an event"),
            ] {
                let text = reminder(&stand_up(countdown), content, Writes::default());
                assert_eq!(text.title, title);
                assert_eq!(text.body, "Open my-mail to see it");
            }
        }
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
