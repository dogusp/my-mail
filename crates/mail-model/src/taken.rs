//! What came by mail about a meeting and is to be written into a calendar ([`EventWork::Take`](crate::EventWork::Take)).
//!
//! The mail's own text is stored, never what it was found to mean: that is worked out against the event **as it is when it is
//! written**. What was worked out at the click could be old by then, and would undo what somebody did meanwhile.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::EmailAddress;

/// Longer texts are never taken into a calendar: a meeting with that much in it is no meeting.
pub const MAX_CAME: usize = 256 * 1024;

/// A message about a meeting, as its mail had it. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameByMail {
    /// The iCalendar text, with its `METHOD`. It is a stranger's.
    pub text: String,
    /// Who may send for the organiser, going by the organiser's own mails before this one: the event itself proves nothing of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub delegates: Vec<ActsFor>,
}

impl fmt::Debug for CameByMail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CameByMail")
            .field("len", &self.text.len())
            .field("delegates", &self.delegates.len())
            .finish()
    }
}

/// `who` may send for `them`. `Debug` shows neither.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActsFor {
    /// The one who may.
    pub who: EmailAddress,
    /// The one they send for.
    pub them: EmailAddress,
}

impl fmt::Debug for ActsFor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ActsFor")
    }
}

/// Why something from a mail may be written into a calendar. A mail whose sender failed the check is never taken, so there is no
/// word for it here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TakenBy {
    /// Nobody was asked: the sender is proven, and says only what is theirs to say. Both are looked at once more before it is
    /// written, and a meeting the calendar doesn't have is never put there this way.
    Itself,
    /// The user pressed a button that says so. Nobody could tell for certain who sent the mail, or the user has to say something to it.
    User,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_of_a_mail_is_in_a_log() {
        let came = CameByMail {
            text: "BEGIN:VCALENDAR\r\nSUMMARY:Secret party\r\n".to_owned(),
            delegates: vec![ActsFor {
                who: "sam@example.org".parse().unwrap(),
                them: "priya@example.org".parse().unwrap(),
            }],
        };
        let shown = format!("{came:?} {:?}", came.delegates);
        for word in ["Secret", "example", "VCALENDAR"] {
            assert!(!shown.contains(word), "{shown}");
        }
    }
}
