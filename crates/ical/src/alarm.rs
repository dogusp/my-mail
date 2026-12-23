//! Reminders (`VALARM`, RFC 5545 3.6.6 and RFC 9074).

use jiff::Timestamp;

use crate::content::{Component, Property};
use crate::time::{CalendarTime, Length};

/// When a reminder comes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// This long after the start; before it when it is below 0.
    Start(Length),
    /// This long after the end.
    End(Length),
    /// At this moment.
    At(Timestamp),
}

impl Trigger {
    /// Some minutes before the start.
    #[must_use]
    pub const fn minutes_before(minutes: u16) -> Self {
        Self::Start(Length::minutes(-(minutes as i32)))
    }

    /// The moment, for an event from `start` to `end`.
    #[must_use]
    pub fn moment(self, start: Timestamp, end: Timestamp) -> Option<Timestamp> {
        match self {
            Self::Start(length) => start.checked_add(length.exact()).ok(),
            Self::End(length) => end.checked_add(length.exact()).ok(),
            Self::At(at) => Some(at),
        }
    }

    fn read(property: &Property) -> Option<Self> {
        if let Some(length) = Length::parse(property.value()) {
            return Some(if property.has("RELATED", "END") {
                Self::End(length)
            } else {
                Self::Start(length)
            });
        }
        // Only UTC is allowed. Apple writes a time in 1976 to say "never".
        match CalendarTime::read(property)? {
            CalendarTime::Utc(at) => jiff::tz::Offset::UTC.to_timestamp(at).ok().map(Self::At),
            _ => None,
        }
    }

    fn to_property(self) -> Property {
        match self {
            Self::Start(length) => Property::raw("TRIGGER", length.to_string()),
            Self::End(length) => {
                Property::raw("TRIGGER", length.to_string()).with("RELATED", "END")
            }
            Self::At(at) => Property::raw("TRIGGER", CalendarTime::from_moment(at).value())
                .with("VALUE", "DATE-TIME"),
        }
    }
}

/// What a reminder does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlarmAction {
    /// Shows something.
    Show,
    /// Plays a sound.
    Sound,
    /// Sends mail, which the server does.
    Mail,
    /// Something else, or nothing (`NONE`, as Apple writes for "no reminder").
    Other,
}

/// A reminder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarm {
    /// When.
    pub trigger: Trigger,
    /// What it does.
    pub action: AlarmAction,
    /// Until when it was seen and closed, on whichever device (RFC 9074 6.1): what was to come by then is over.
    pub acknowledged: Option<Timestamp>,
}

impl Alarm {
    /// Reads a `VALARM`; `None` without a time.
    pub(crate) fn read(component: &Component) -> Option<Self> {
        let trigger = component.property("TRIGGER").and_then(Trigger::read)?;
        let action = component.value("ACTION").unwrap_or_default();
        let is = |name: &str| action.eq_ignore_ascii_case(name);
        Some(Self {
            trigger,
            action: if is("DISPLAY") {
                AlarmAction::Show
            } else if is("AUDIO") {
                AlarmAction::Sound
            } else if is("EMAIL") {
                AlarmAction::Mail
            } else {
                AlarmAction::Other
            },
            acknowledged: component
                .property("ACKNOWLEDGED")
                .or_else(|| component.property("X-MOZ-LASTACK"))
                .and_then(moment),
        })
    }

    /// Whether my-mail reminds by it: a window or a sound, not a mail.
    #[must_use]
    pub const fn is_shown(&self) -> bool {
        matches!(self.action, AlarmAction::Show | AlarmAction::Sound)
    }
}

/// A reminder that shows `text`.
pub(crate) fn component(trigger: Trigger, text: &str) -> Component {
    let mut alarm = Component::new("VALARM");
    alarm.push(Property::raw("ACTION", "DISPLAY"));
    alarm.push(trigger.to_property());
    // It has to have one (RFC 5545 3.6.6).
    alarm.push(Property::text(
        "DESCRIPTION",
        if text.is_empty() { "Reminder" } else { text },
    ));
    alarm
}

/// A property that is a moment (`DTSTAMP`). RFC 5545 wants UTC, and what has no zone is taken for it.
pub(crate) fn moment(property: &Property) -> Option<Timestamp> {
    let time = CalendarTime::read(property)?;
    jiff::tz::Offset::UTC.to_timestamp(time.clock()).ok()
}
