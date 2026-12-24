//! The text of "Copy details", for whoever reports a problem: versions and the surroundings, never an
//! address, a name, a folder or a path.

use jiff::tz::TimeZone;
use my_mail_model::Timestamp;

use super::note::LastProblem;
use super::package::Package;
use crate::status::AccountKinds;
use crate::times;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The longest word taken from the surroundings.
const LONGEST: usize = 60;

/// What the text is made from.
pub(super) struct Facts<'a> {
    pub(super) package: Option<Package>,
    pub(super) qt: &'a str,
    pub(super) window_system: &'a str,
    pub(super) dark: bool,
    pub(super) text_size: u32,
    /// `$XDG_CURRENT_DESKTOP`.
    pub(super) desktop: Option<&'a str>,
    pub(super) accounts: AccountKinds,
    pub(super) last_problem: Option<LastProblem>,
}

/// One line, without anything a variable has no reason to hold.
fn word(text: &str) -> String {
    let clean = text.chars().filter(|c| !c.is_control());
    let clean: String = clean.take(LONGEST).collect();
    match clean.trim() {
        "" => "unknown".to_owned(),
        clean => clean.to_owned(),
    }
}

pub(super) fn text(facts: &Facts<'_>, now: Timestamp, zone: &TimeZone) -> String {
    let AccountKinds {
        work,
        personal,
        other,
    } = facts.accounts;
    let counted = [(work, "work"), (personal, "personal"), (other, "other")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, kind)| format!("{count} {kind}"))
        .collect::<Vec<_>>();
    let accounts = if counted.is_empty() {
        "none".to_owned()
    } else {
        counted.join(", ")
    };
    let problem = facts.last_problem.map_or_else(
        || "none".to_owned(),
        |problem| {
            let signal = problem.signal();
            let signal = signal.map_or_else(String::new, |signal| format!(" ({signal})"));
            let at = when(problem.at(), now, zone);
            format!("stopped unexpectedly, {at}{signal}")
        },
    );
    let package = facts
        .package
        .map_or_else(String::new, |package| format!(" ({})", package.name()));
    format!(
        "my-mail {}{}\nQt {} \u{b7} {} \u{b7} {}, {}% text\nDesktop: {}\nAccounts: {accounts}\nLast problem: {problem}\n",
        crate::VERSION,
        package,
        word(facts.qt),
        word(facts.window_system),
        if facts.dark { "dark" } else { "light" },
        facts.text_size,
        word(facts.desktop.unwrap_or_default()),
    )
}

/// `today 09:51`, `yesterday 09:51`, `12 Dec 2026 09:51`.
fn when(at: Timestamp, now: Timestamp, zone: &TimeZone) -> String {
    let Some((day, hour, minute)) = times::local(at, zone) else {
        return "at an unknown time".to_owned();
    };
    let days = times::today(now, zone).epoch_days() - day.epoch_days();
    let date = match days {
        0 => "today".to_owned(),
        1 => "yesterday".to_owned(),
        _ => {
            let (year, month, date) = day.date();
            let month = MONTHS.get(usize::from(month).saturating_sub(1));
            format!("{date} {} {year}", month.unwrap_or(&""))
        }
    };
    format!("{date} {hour:02}:{minute:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moment(text: &str) -> Timestamp {
        let at: jiff::Timestamp = text.parse().unwrap();
        Timestamp::from_unix_millis(at.as_millisecond())
    }

    fn facts() -> Facts<'static> {
        Facts {
            package: Some(Package::Flatpak),
            qt: "6.12.0",
            window_system: "Wayland",
            dark: true,
            text_size: 100,
            desktop: Some("GNOME"),
            accounts: AccountKinds {
                work: 1,
                personal: 1,
                other: 0,
            },
            last_problem: None,
        }
    }

    #[test]
    fn the_text_is_as_drawn() {
        let now = moment("2026-12-22T12:00:00Z");
        let expected = format!(
            "my-mail {} (Flatpak)\nQt 6.12.0 \u{b7} Wayland \u{b7} dark, 100% text\nDesktop: GNOME\n\
             Accounts: 1 work, 1 personal\nLast problem: none\n",
            crate::VERSION
        );
        assert_eq!(text(&facts(), now, &TimeZone::UTC), expected);
    }

    #[test]
    fn accounts_are_counted_by_kind_and_a_kind_without_any_is_not_named() {
        let line = |work, personal, other| {
            let accounts = AccountKinds {
                work,
                personal,
                other,
            };
            let facts = Facts {
                accounts,
                ..facts()
            };
            let text = text(&facts, moment("2026-12-22T12:00:00Z"), &TimeZone::UTC);
            text.lines().nth(3).unwrap().to_owned()
        };
        assert_eq!(line(2, 0, 0), "Accounts: 2 work");
        assert_eq!(line(0, 1, 0), "Accounts: 1 personal");
        assert_eq!(line(0, 0, 3), "Accounts: 3 other");
        assert_eq!(line(1, 2, 3), "Accounts: 1 work, 2 personal, 3 other");
    }

    #[test]
    fn what_is_missing_or_strange_does_not_break_a_line() {
        let facts = Facts {
            package: None,
            window_system: " \n",
            desktop: None,
            qt: "6\n7",
            accounts: AccountKinds::default(),
            ..facts()
        };
        let text = text(&facts, moment("2026-12-22T12:00:00Z"), &TimeZone::UTC);
        assert_eq!(text.lines().count(), 5);
        assert!(text.contains("Qt 67 \u{b7} unknown") && text.contains("Desktop: unknown"));
        assert!(text.contains("Accounts: none") && !text.contains("Flatpak"));
    }

    #[test]
    fn a_problem_says_when_where_the_user_is() {
        let zone = TimeZone::fixed(jiff::tz::offset(3));
        let now = moment("2026-12-22T01:00:00Z");
        for (at, said) in [
            ("2026-12-21T22:51:00Z", "today 01:51"),
            ("2026-12-21T20:51:00Z", "yesterday 23:51"),
            ("2026-12-01T06:05:00Z", "1 Dec 2026 09:05"),
        ] {
            assert_eq!(when(moment(at), now, &zone), said);
        }
    }
}
