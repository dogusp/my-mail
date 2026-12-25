//! The words of Settings → Calendar (DESIGN §3.31).

/// The working hours end before they begin, as in an event's window.
pub(crate) const HOURS_PROBLEM: &str = "The end is before the start.";

/// A choice of "Remind me": so many minutes before the start.
pub(crate) fn reminder(minutes: Option<u32>) -> String {
    match minutes {
        None => "None".to_owned(),
        Some(0) => "When it starts".to_owned(),
        Some(60) => "1 hour before".to_owned(),
        Some(1440) => "1 day before".to_owned(),
        Some(minutes) => format!("{minutes} minutes before"),
    }
}

/// Whose working days and hours these are.
pub(crate) fn from_mailbox(address: &str) -> String {
    format!("From your mailbox, {address}")
}

#[cfg(test)]
mod tests {
    use my_mail_core::calendar::REMINDERS;

    use super::*;

    #[test]
    fn every_reminder_has_its_words() {
        assert_eq!(
            REMINDERS.map(reminder),
            [
                "None",
                "When it starts",
                "5 minutes before",
                "10 minutes before",
                "15 minutes before",
                "30 minutes before",
                "1 hour before",
                "1 day before",
            ]
        );
    }

    #[test]
    fn whose_hours_they_are() {
        assert_eq!(
            from_mailbox("me@example.com"),
            "From your mailbox, me@example.com"
        );
    }
}
