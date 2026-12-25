//! What is said about opening a colleague's calendar (DESIGN §3.27, "Open a shared calendar…"), and the mails to them. Plain Rust, tested
//! without Qt.

use my_mail_core::calendar::{Colleague, SharedCannot};
use my_mail_core::{AccountId, DisplayName, EmailAddress, Recipient};

use super::actions_text::not_done;
use super::compose;
use super::message_text::given_name;
use super::reading_view::Notice;

/// The entry that asks for one: in the menu of an account's row, and what the dialog is called.
pub(crate) const OPEN: &str = "Open a shared calendar…";

pub(crate) const PERMISSION: &str = "The first time, Microsoft asks for one more permission in the browser: to read and change \
     calendars that others share with you. my-mail uses it only for those you open here.";
pub(crate) const IN_BROWSER: (&str, &str) = (
    "Finish in your browser",
    "Microsoft asks there whether my-mail may also use calendars that others share with you. Come back here afterwards.",
);
pub(crate) const WAITING: &str = "Waiting for Microsoft…";
pub(crate) const ONLY_BUSY: &str = "Only when they are busy";
pub(crate) const NOT_OPENED: &str = "That calendar can't be opened";
pub(crate) const NO_END: &str = "The end is missing: it looks like name@example.com.";
pub(crate) const OFFLINE: &str = "You're offline. A calendar can be opened when you're back.";
const NOT_WRITTEN: &str = "Couldn't save this on your computer. Try again.";
const SUBJECT: &str = "Could you share your calendar with me?";

/// Whose calendar it is, as far as anybody knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Person {
    pub(crate) who: EmailAddress,
    /// Their name; empty where nobody has one, or where it could be taken for another address.
    pub(crate) name: DisplayName,
}

impl Person {
    pub(crate) fn new(name: &str, who: EmailAddress) -> Self {
        let named = Recipient::new(name, who.clone());
        let name = if named.name().looks_like_address() {
            DisplayName::default()
        } else {
            named.name().clone()
        };
        Self { who, name }
    }

    /// Whose calendar stands in the list, by the name it has there.
    pub(crate) fn of(colleague: &Colleague, name: &str) -> Self {
        Self::new(name, colleague.who.clone())
    }

    fn first(&self) -> Option<&str> {
        given_name(self.name.as_str())
    }

    /// "Mara", or `them` where nobody knows a name.
    fn or<'a>(&'a self, them: &'a str) -> &'a str {
        self.first().unwrap_or(them)
    }
}

/// "Mara shares only when they are busy…"
pub(crate) fn only_busy(person: &Person) -> String {
    let shares = person.first().map_or_else(
        || "They share".to_owned(),
        |first| format!("{first} shares"),
    );
    format!("{shares} only when they are busy. You would see blocks without titles or places.")
}

/// "Microsoft says no for paul.novak@example.com…" Whether the address or the sharing is missing, it doesn't say.
pub(crate) fn refused(person: &Person) -> String {
    let have = person.first().map_or_else(
        || "They haven't".to_owned(),
        |first| format!("{first} hasn't"),
    );
    format!(
        "Microsoft says no for {}. {have} shared the calendar with you, or the address isn't right.",
        person.who.as_str()
    )
}

/// "Ask Mara for more…"
pub(crate) fn ask_for_more(person: &Person) -> String {
    format!("Ask {} for more…", person.or("them"))
}

/// "Ask Paul…"
pub(crate) fn ask(person: &Person) -> String {
    format!("Ask {}…", person.or("them"))
}

/// "Write to Mara"; to the address where nobody knows a name.
pub(crate) fn write(person: &Person) -> String {
    format!("Write to {}", person.or(person.who.as_str()))
}

/// Why it can't be opened, under the field. `account` is what the account is called.
pub(crate) fn problem(why: SharedCannot, account: &str, person: &Person) -> String {
    match why {
        SharedCannot::Offline => OFFLINE.to_owned(),
        SharedCannot::SignInAgain => format!("{account} has to be signed in again first."),
        SharedCannot::KeyringLocked => "The keyring is locked. Unlock it and try again.".to_owned(),
        SharedCannot::Forbidden | SharedCannot::NotOffered => {
            "Your organisation doesn't let my-mail open calendars of others.".to_owned()
        }
        SharedCannot::NoAnswer => "Microsoft doesn't answer. Try again in a moment.".to_owned(),
        SharedCannot::HasChanges => has_changes(person),
        SharedCannot::Gone | SharedCannot::NotWritten => NOT_WRITTEN.to_owned(),
    }
}

/// Something in the calendar that is there of them waits for the server.
fn has_changes(person: &Person) -> String {
    let theirs = person.first().map_or_else(
        || "that calendar".to_owned(),
        |first| format!("{first}'s calendar"),
    );
    format!("Changes in {theirs} aren't saved online yet. Try again when they are.")
}

/// The toast after it was opened.
pub(crate) fn opened(name: &str, can_change: bool) -> String {
    let is_there = format!("{name}'s calendar is in your list.");
    if can_change {
        is_there
    } else {
        format!("{is_there} You can only read it.")
    }
}

/// The toast's Undo was not possible; `None` where there is nothing to say.
pub(crate) fn not_taken_back(why: SharedCannot, person: &Person) -> Option<Notice> {
    match why {
        SharedCannot::HasChanges => Some(Notice {
            text: has_changes(person),
            offer: None,
            error: true,
            undoable: false,
        }),
        SharedCannot::NotWritten => Some(not_done()),
        // It is gone already, which was the wish.
        SharedCannot::Gone
        // No server is asked to take it back.
        | SharedCannot::NotOffered
        | SharedCannot::Offline
        | SharedCannot::SignInAgain
        | SharedCannot::KeyringLocked
        | SharedCannot::Forbidden
        | SharedCannot::NoAnswer => None,
    }
}

// ----- The mails -----

/// A mail to a colleague, which the user reads and sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Letter {
    pub(crate) account: AccountId,
    pub(crate) to: Recipient,
    pub(crate) subject: &'static str,
    pub(crate) text: String,
}

impl Letter {
    /// An empty one.
    pub(crate) fn blank(account: AccountId, person: &Person) -> Self {
        Self {
            account,
            to: Recipient::new(person.name.as_str(), person.who.clone()),
            subject: "",
            text: String::new(),
        }
    }

    /// The one that asks for their calendar.
    pub(crate) fn asking(account: AccountId, person: &Person) -> Self {
        let hi = person
            .first()
            .map_or_else(|| "Hi".to_owned(), |first| format!("Hi {first}"));
        Self {
            subject: SUBJECT,
            text: format!(
                "{hi}, could you share your calendar with me? Reading is enough. Thank you."
            ),
            ..Self::blank(account, person)
        }
    }

    /// Opens it in a window of its own.
    pub(crate) fn open(self) {
        compose::run(|desk| {
            desk.write_to_one(
                self.account,
                Some(self.to),
                self.subject.to_owned(),
                self.text,
            );
        });
    }
}

#[cfg(test)]
#[path = "shared_calendar_text_tests.rs"]
mod tests;
