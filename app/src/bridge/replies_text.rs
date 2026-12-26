//! The words of automatic replies (DESIGN §3.22, §3.23). Plain Rust, tested without Qt.

use my_mail_core::{Narrowed, Problem, ProblemReason, ReminderOf, RepliesMistake, RepliesOn, Zone};

use super::reading_text::reason;
use super::when::Calendar;

/// Why something failed, as the middle of a sentence. `whose` is the provider's name, or "The server".
fn why(problem: &Problem, whose: &str) -> String {
    let words = match problem.reason {
        ProblemReason::Offline => "You're offline",
        ProblemReason::SignInAgain => "This account needs you to sign in again",
        ProblemReason::KeyringLocked => "Your system's keyring is locked",
        ProblemReason::Busy => return format!("{whose} is slow to answer"),
        ProblemReason::NoAnswer => return format!("{whose} didn't answer as expected"),
        ProblemReason::NotAllowed => "Your organisation doesn't allow it",
        ProblemReason::PermissionMissing => "my-mail needs one more permission",
        ProblemReason::ApiDisabled => "The Gmail API is off",
        ProblemReason::PrivateServer => {
            "Your mail server can't be reached safely from this network"
        }
        ProblemReason::NotSecure => "There is no secure connection to your mail server",
        ProblemReason::MailboxUnavailable => "This account has no mailbox my-mail can reach",
        _ => "Something unexpected went wrong",
    };
    words.to_owned()
}

/// Why they could not be read, and what helps.
pub(crate) fn not_read(problem: &Problem, whose: &str) -> String {
    reason(problem.reason, whose)
}

/// Fewer than all get them, as it is set at Google; my-mail only says so.
pub(crate) const fn narrowed(to: Narrowed) -> &'static str {
    match to {
        Narrowed::Contacts => "At Google it is set that only your contacts get this.",
        Narrowed::Organisation => {
            "At Google it is set that only people in your organisation get this."
        }
        Narrowed::ContactsInOrganisation => {
            "At Google it is set that only your contacts in your organisation get this."
        }
    }
}

/// No answer came, and it was not found out yet what became of the change.
pub(crate) const NOT_SURE: &str = "my-mail isn't sure your last change was saved.";

/// They could not be saved; `on` is what is true all the same.
pub(crate) fn not_saved(problem: &Problem, on: &RepliesOn, whose: &str) -> String {
    let why = why(problem, whose);
    match on {
        RepliesOn::Off => {
            format!("Couldn't turn on the automatic replies. {why}; nobody gets a reply yet.")
        }
        _ => format!("Couldn't save the changes. {why}; people still get the text from before."),
    }
}

/// How long ago they were read, while there is no connection.
pub(crate) fn as_of(calendar: &Calendar, read_at: my_mail_core::Timestamp) -> String {
    let when = match calendar.behind(read_at) {
        (day, time) if day == "today" => format!("at {time}"),
        (day, time) if day == "yesterday" => format!("yesterday at {time}"),
        (day, time) => format!("on {day} at {time}"),
    };
    format!("You're offline. This is how it was {when}; it can be changed when you're back online.")
}

/// What is true at the provider: "On since Monday 08:00".
pub(crate) fn state(calendar: &Calendar, on: &RepliesOn) -> String {
    match on {
        RepliesOn::Off => String::new(),
        RepliesOn::On { since: None } => "On".to_owned(),
        RepliesOn::On { since: Some(since) } => {
            let (day, time) = calendar.behind(*since);
            format!("On since {day} {time}")
        }
        RepliesOn::Scheduled { from, .. } => {
            let (day, time) = calendar.ahead(*from);
            format!("They start {day} {time}")
        }
        RepliesOn::OnUntil { until } => {
            let (day, time) = calendar.ahead(*until);
            format!("On until {day} {time}")
        }
    }
}

pub(crate) const fn mistake(mistake: RepliesMistake) -> &'static str {
    match mistake {
        RepliesMistake::EndBeforeStart => "The end is before the start.",
        RepliesMistake::Over => "The end is already over.",
    }
}

/// "UTC+1", "UTC-5", "UTC+5:30".
fn offset(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    match rest {
        0 => format!("UTC{sign}{hours}"),
        rest => format!("UTC{sign}{hours}:{rest:02}"),
    }
}

/// The zone of the form: "Berlin time (UTC+1)".
pub(crate) fn clock(city: &str, minutes: i32) -> String {
    match city {
        "UTC" => "UTC".to_owned(),
        city => format!("{city} time ({})", offset(minutes)),
    }
}

/// "one hour earlier", "2 hours later"; empty for the same time.
fn from_here(minutes: i32) -> String {
    let direction = if minutes < 0 { "earlier" } else { "later" };
    let (hours, rest) = (minutes.abs() / 60, minutes.abs() % 60);
    let hours = match hours {
        0 => String::new(),
        1 => "one hour ".to_owned(),
        hours => format!("{hours} hours "),
    };
    let rest = match rest {
        0 => String::new(),
        rest => format!("{rest} minutes "),
    };
    if minutes == 0 {
        String::new()
    } else {
        format!("{hours}{rest}{direction}")
    }
}

/// What stands beside a zone: "UTC+0 · one hour earlier", "this computer · UTC+1". `here` is how far
/// this computer is ahead of UTC.
pub(crate) fn zone(zone: &Zone, here: Option<i32>) -> String {
    let offset = offset(zone.offset_minutes);
    let whose = match (zone.is_computers, zone.is_mailboxes) {
        (true, true) => "this computer and mailbox",
        (true, false) => "this computer",
        (false, true) => "mailbox",
        (false, false) => {
            let far = here.map(|here| from_here(zone.offset_minutes - here));
            return match far {
                Some(far) if far.is_empty() => format!("{offset} · same time as here"),
                Some(far) => format!("{offset} · {far}"),
                None => offset,
            };
        }
    };
    format!("{whose} · {offset}")
}

/// "Work", "Work and Personal", "Work, Personal and sam@example.org".
fn all_of(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The bar over the list, and what its button says; empty when nobody gets one. With one account it can
/// be turned off there.
pub(crate) fn reminder<'a>(
    calendar: &Calendar,
    on: &[ReminderOf],
    name: impl Fn(&ReminderOf) -> &'a str,
) -> (String, &'static str) {
    match on {
        [] => (String::new(), ""),
        [one] => {
            let text = match one.until {
                Some(until) => {
                    format!("Automatic replies on until {}", calendar.until_short(until))
                }
                None => "Automatic replies are on".to_owned(),
            };
            (text, "Turn off")
        }
        several => {
            let names: Vec<&str> = several.iter().map(name).collect();
            let text = format!("Automatic replies are on in {}.", all_of(&names));
            (text, "Show")
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountId, Timestamp};

    use super::super::when::tests::{NOW, calendar};
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn at(hours: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + hours * HOUR)
    }

    fn problem(reason: ProblemReason) -> Problem {
        Problem {
            reason,
            details: "503".to_owned(),
        }
    }

    #[test]
    fn a_save_that_failed_says_what_is_true_all_the_same() {
        assert_eq!(
            not_saved(
                &problem(ProblemReason::NoAnswer),
                &RepliesOn::Off,
                "Microsoft"
            ),
            "Couldn't turn on the automatic replies. Microsoft didn't answer as expected; nobody gets \
             a reply yet."
        );
        let on = RepliesOn::On { since: None };
        assert_eq!(
            not_saved(&problem(ProblemReason::Offline), &on, "Google"),
            "Couldn't save the changes. You're offline; people still get the text from before."
        );
        for reason in [
            ProblemReason::SignInAgain,
            ProblemReason::KeyringLocked,
            ProblemReason::Busy,
            ProblemReason::NotAllowed,
            ProblemReason::MailboxUnavailable,
            ProblemReason::Unexpected,
        ] {
            assert!(
                !why(&problem(reason), "Google").ends_with('.'),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn whoever_does_not_answer_is_named() {
        let busy = problem(ProblemReason::Busy);
        let silent = problem(ProblemReason::NoAnswer);
        assert_eq!(why(&busy, "Google"), "Google is slow to answer");
        assert_eq!(
            not_read(&busy, "Google"),
            "Google is slow to answer. Try again in a moment."
        );
        assert_eq!(
            not_read(&silent, "The server"),
            "The server didn't answer as expected. Trying again usually helps."
        );
        assert_eq!(
            not_read(&problem(ProblemReason::Offline), "Google"),
            "You're offline. Try again when you're back online."
        );
    }

    #[test]
    fn whom_google_narrows_them_to_is_said() {
        for (to, whom) in [
            (Narrowed::Contacts, "your contacts"),
            (Narrowed::Organisation, "people in your organisation"),
            (
                Narrowed::ContactsInOrganisation,
                "your contacts in your organisation",
            ),
        ] {
            let text = format!("At Google it is set that only {whom} get this.");
            assert_eq!(narrowed(to), text);
        }
    }

    #[test]
    fn what_is_true_has_its_time() {
        let calendar = calendar(NOW);
        let state = |on| state(&calendar, &on);
        assert_eq!(state(RepliesOn::Off), "");
        assert_eq!(state(RepliesOn::On { since: None }), "On");
        let since = Some(at(-74));
        assert_eq!(state(RepliesOn::On { since }), "On since Monday 08:00");
        let (from, until) = (at(31), at(18 * 24 - 2));
        assert_eq!(
            state(RepliesOn::Scheduled {
                from,
                until: Some(until)
            }),
            "They start tomorrow 17:00"
        );
        assert_eq!(
            state(RepliesOn::OnUntil { until }),
            "On until 4 January 2027 08:00"
        );
        for (hours, when) in [
            (-1, "at 09:00"),
            (-24, "yesterday at 10:00"),
            (-72, "on Monday at 10:00"),
        ] {
            let text = as_of(&calendar, at(hours));
            assert!(text.starts_with(&format!("You're offline. This is how it was {when};")));
        }
    }

    #[test]
    fn zones_are_told_from_here() {
        let one = |offset_minutes, is_computers, is_mailboxes| Zone {
            id: "Europe/Lisbon".to_owned(),
            city: "Lisbon".to_owned(),
            offset_minutes,
            is_computers,
            is_mailboxes,
        };
        let here = Some(60);
        for (which, text) in [
            (one(0, false, false), "UTC+0 · one hour earlier"),
            (one(180, false, false), "UTC+3 · 2 hours later"),
            (one(-300, false, false), "UTC-5 · 6 hours earlier"),
            (
                one(330, false, false),
                "UTC+5:30 · 4 hours 30 minutes later",
            ),
            (one(60, false, false), "UTC+1 · same time as here"),
            (one(60, true, false), "this computer · UTC+1"),
            (one(0, false, true), "mailbox · UTC+0"),
            (one(60, true, true), "this computer and mailbox · UTC+1"),
        ] {
            assert_eq!(zone(&which, here), text);
        }
        assert_eq!(zone(&one(-210, false, false), None), "UTC-3:30");
        assert_eq!(clock("Berlin", 60), "Berlin time (UTC+1)");
        assert_eq!(clock("UTC", 0), "UTC");
    }

    #[test]
    fn the_reminder_names_the_accounts_when_there_are_several() {
        let calendar = calendar(NOW);
        let of = |until| ReminderOf {
            account: AccountId::random(),
            until,
        };
        let mut names = ["Personal", "sam@example.org", "Work"].into_iter().cycle();
        let one = |on: &[ReminderOf]| reminder(&calendar, on, |_| "Work");
        assert_eq!(one(&[]), (String::new(), ""));
        assert_eq!(
            one(&[of(None)]),
            ("Automatic replies are on".to_owned(), "Turn off")
        );
        assert_eq!(
            one(&[of(Some(at(22)))]).0,
            "Automatic replies on until Fri 08:00"
        );
        let two = [of(None), of(Some(at(5)))];
        assert_eq!(
            one(&two),
            (
                "Automatic replies are on in Work and Work.".to_owned(),
                "Show"
            )
        );
        let three: Vec<&str> = names.by_ref().take(3).collect();
        assert_eq!(all_of(&three), "Personal, sam@example.org and Work");
    }
}
