//! The user's own calendars: made, given another name or colour, and deleted.
//!
//! What may be done is said beside each calendar: [`CalendarRights::rename`](my_mail_model::CalendarRights::rename),
//! [`CalendarRights::remove`](my_mail_model::CalendarRights::remove) and
//! [`CalendarRecord::keeps_colour`]; whether one can be made, by
//! [`CalendarAbilities::new_calendars`](my_mail_model::CalendarAbilities::new_calendars). It is asked again here, as somebody
//! else's calendar and the account's main one are never touched. **Hiding a calendar is no call**: that is said on this
//! computer alone, for any calendar.

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{
    CalendarCall, CalendarOutcome, CalendarRecord, CalendarWork, NewItemKey, RemoteId, Rgb,
};

use super::error::{CalendarError, Refusal};
use super::{Attempt, Calendars};
use crate::error::ErrorKind;

/// A calendar to be made.
pub(super) struct NewCalendar<'a> {
    pub(super) key: &'a NewItemKey,
    pub(super) name: &'a str,
    pub(super) colour: Option<Rgb>,
    /// Those there were before.
    pub(super) known: &'a [RemoteId],
}

impl NewCalendar<'_> {
    /// The one an earlier try made, among those there are now. Two providers take no name of ours for it.
    pub(super) fn among<'c, T>(
        &self,
        all: &'c [T],
        says: impl Fn(&T) -> (&str, &str),
    ) -> Option<&'c T> {
        all.iter().find(|one| {
            let (id, name) = says(one);
            name.trim() == self.name && !self.known.iter().any(|known| known.as_str() == id)
        })
    }
}

/// What a calendar is after a change, beside what was wished.
pub(super) fn saved(
    calendar: Option<CalendarRecord>,
    name: Option<&str>,
    colour: Option<Rgb>,
) -> Result<CalendarOutcome, CalendarError> {
    let calendar = calendar.ok_or(CalendarError::Unsettled)?;
    let now = &calendar.calendar;
    let is_named = name.is_none_or(|name| now.name.trim() == name);
    let is_coloured = colour.is_none() || now.colour == colour;
    Ok(CalendarOutcome::Saved {
        is_as_wished: is_named && is_coloured,
        calendar: Box::new(calendar),
    })
}

/// What an error comes to when it says that the calendar is not there.
pub(super) fn or_gone(
    result: Result<CalendarOutcome, CalendarError>,
) -> Result<CalendarOutcome, CalendarError> {
    match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(CalendarOutcome::Gone),
        result => result,
    }
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// Makes, changes or deletes one of the user's own calendars. The core asks before one is deleted.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]: [`Refusal::NotYours`] for what the user may not do with it, and [`Refusal::MainCalendar`] when the
    /// main one is to be deleted. After every one that is no [`Refusal`] the same call may be made again, as [`Attempt::Again`].
    pub async fn write_calendar(
        &self,
        call: &CalendarCall,
        attempt: Attempt,
    ) -> Result<CalendarOutcome, CalendarError> {
        let checked = |name: &str| -> Result<String, Refusal> {
            let name = name.trim();
            if name.is_empty() || name.contains(char::is_control) {
                return Err(Refusal::Invalid("a calendar without a name"));
            }
            Ok(name.to_owned())
        };
        match &call.work {
            CalendarWork::Create {
                key,
                name,
                colour,
                known,
            } => {
                let new = NewCalendar {
                    key,
                    name: &checked(name)?,
                    colour: *colour,
                    known,
                };
                match self {
                    Self::Microsoft(client) => client.new_calendar(&new, attempt).await,
                    Self::Google(client) => client.new_calendar(&new, attempt).await,
                    Self::Dav(client) => client.new_calendar(&new).await,
                }
            }
            CalendarWork::Change {
                name: None,
                colour: None,
                ..
            } => Err(Refusal::Invalid("a change that changes nothing").into()),
            CalendarWork::Change {
                calendar,
                name,
                colour,
            } => {
                let name = name.as_deref().map(checked).transpose()?;
                let name = name.as_deref();
                or_gone(match self {
                    Self::Microsoft(client) => {
                        client.change_calendar(calendar, name, *colour).await
                    }
                    Self::Google(client) => client.change_calendar(calendar, name, *colour).await,
                    Self::Dav(client) => client.change_calendar(calendar, name, *colour).await,
                })
            }
            CalendarWork::Delete { calendar } => or_gone(match self {
                Self::Microsoft(client) => client.delete_calendar(calendar).await,
                Self::Google(client) => client.delete_calendar(calendar).await,
                Self::Dav(client) => client.delete_calendar(calendar).await,
            }),
        }
    }
}
