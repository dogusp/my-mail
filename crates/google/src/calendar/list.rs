//! The calendars of an account.
//!
//! <https://developers.google.com/workspace/calendar/api/v3/reference/calendarList>, `…/calendars`,
//! <https://developers.google.com/workspace/calendar/api/concepts/sharing> (read 2026-12-23).

use std::fmt;

use my_mail_gmail::AccessTokens;
use my_mail_model::address_key;
use reqwest::Method;
use serde_json::{Map, Value, json};

use super::record::Reminder;
use crate::client::{CalendarClient, all_pages, if_there, object, take_list};
use crate::error::{GoogleError, Service};
use crate::ids::CalendarId;
use crate::text::{self, MAX_LINE, flag, line, one_line};

/// A colour, `0xRRGGBB`, and one for the words on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarColour {
    /// The colour.
    pub ground: u32,
    /// The colour of words on it, as Google chose it.
    pub words: u32,
}

impl CalendarColour {
    fn read(raw: &Map<String, Value>) -> Option<Self> {
        let colour = |name: &str| {
            let digits = raw.get(name)?.as_str()?.strip_prefix('#')?;
            (digits.len() == 6 && digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
                .then(|| u32::from_str_radix(digits, 16).ok())?
        };
        Some(Self {
            ground: colour("backgroundColor")?,
            words: colour("foregroundColor").unwrap_or(0),
        })
    }
}

/// What the user is to a calendar (`accessRole`), from least to most.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// Sees when it is busy, and nothing else.
    SeesBusy,
    /// Reads it; private events are only busy times.
    Reads,
    /// Changes it, but for private events, which are only busy times.
    WritesAllButPrivate,
    /// Changes it and reads private events.
    Writes,
    /// Shares it too.
    Owns,
}

/// What the user can do with a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own, answered yes or no"
)]
pub struct CalendarRights {
    /// See what an event is, not only that there is one.
    pub can_see_details: bool,
    /// See what a private event is.
    pub can_see_private: bool,
    /// Make, change and delete events.
    pub can_change: bool,
    /// Change its name for everybody. Anybody can give it a name for themselves.
    pub can_rename: bool,
    /// Delete it for everybody. Never the account's own calendar.
    pub can_delete: bool,
    /// Take it off the list, where it stays with its owner.
    pub can_leave: bool,
}

/// A calendar in the user's list. `Debug` shows neither its name nor whose it is.
#[derive(Clone, PartialEq, Eq)]
pub struct Calendar {
    /// Its id: for a person's own calendar their address.
    pub id: CalendarId,
    /// The name the user gave it, or its own.
    pub name: String,
    /// What it is about.
    pub description: String,
    /// Its zone, by IANA's name.
    pub zone: String,
    /// Its colour in the user's list.
    pub colour: Option<CalendarColour>,
    /// The account's own calendar.
    pub is_primary: bool,
    /// It is ticked at Google.
    pub is_shown: bool,
    /// What the user is to it.
    pub role: Role,
    /// Whose data it is, for calendars that somebody made.
    pub owner: Option<String>,
    /// New events can have a Google Meet.
    pub has_meet: bool,
    /// The reminders of its events, where they have none of their own.
    pub reminders: Vec<Reminder>,
}

impl fmt::Debug for Calendar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Calendar")
            .field("is_primary", &self.is_primary)
            .field("role", &self.role)
            .field("zone", &self.zone)
            .finish_non_exhaustive()
    }
}

/// The user's calendars.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Calendars {
    /// Those not hidden at Google.
    pub all: Vec<Calendar>,
    /// So many more are there and cannot be read.
    pub unreadable: usize,
}

impl Calendar {
    pub(crate) fn read(value: &Value) -> Option<Self> {
        let raw = value.as_object()?;
        let role = match raw.get("accessRole")?.as_str()? {
            "freeBusyReader" => Role::SeesBusy,
            "writerWithoutPrivateAccess" => Role::WritesAllButPrivate,
            "writer" => Role::Writes,
            "owner" => Role::Owns,
            // Something newer than this version: it can be read, or it would not be in the list.
            _ => Role::Reads,
        };
        let given = line(raw, "summaryOverride");
        let meets = raw
            .get("conferenceProperties")
            .map(|kinds| &kinds["allowedConferenceSolutionTypes"]);
        let meets = meets.and_then(Value::as_array);
        let reminders = raw.get("defaultReminders").and_then(Value::as_array);
        let zone = line(raw, "timeZone");
        Some(Self {
            id: CalendarId::new(raw.get("id")?.as_str()?)?,
            name: if given.is_empty() {
                line(raw, "summary")
            } else {
                given
            },
            description: line(raw, "description"),
            zone: if zone.is_empty() {
                "UTC".to_owned()
            } else {
                zone
            },
            colour: CalendarColour::read(raw),
            is_primary: flag(raw, "primary", false),
            is_shown: flag(raw, "selected", false),
            role,
            owner: Some(line(raw, "dataOwner")).filter(|owner| !owner.is_empty()),
            has_meet: meets.is_some_and(|kinds| kinds.iter().any(|kind| kind == "hangoutsMeet")),
            reminders: reminders
                .into_iter()
                .flatten()
                .filter_map(Reminder::read)
                .collect(),
        })
    }

    /// What the user can do with it.
    #[must_use]
    pub fn rights(&self) -> CalendarRights {
        let is_owned = self.role == Role::Owns;
        CalendarRights {
            can_see_details: self.role > Role::SeesBusy,
            can_see_private: self.role >= Role::Writes,
            can_change: self.role >= Role::WritesAllButPrivate,
            can_rename: is_owned,
            can_delete: is_owned && !self.is_primary,
            can_leave: !is_owned && !self.is_primary,
        }
    }
}

const UNREADABLE: GoogleError = GoogleError::UnexpectedAnswer {
    service: Service::Calendar,
    problem: "the calendar cannot be read",
};

impl<T: AccessTokens> CalendarClient<T> {
    fn list<'a>(
        &self,
        method: Method,
        more: impl IntoIterator<Item = &'a str>,
    ) -> my_mail_gmail::service::ServiceRequest {
        let segments = ["users", "me", "calendarList"];
        self.service
            .request(method, segments.into_iter().chain(more))
    }

    /// Every calendar in the user's list.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn calendars(&self) -> Result<Calendars, GoogleError> {
        let ask = |page: Option<String>| {
            let mut request = self.list(Method::GET, []).query("maxResults", "250");
            if let Some(page) = page {
                request = request.query("pageToken", &page);
            }
            self.json(request)
        };
        let mut found = Calendars::default();
        all_pages(Service::Calendar, ask, |page| {
            for item in take_list(Service::Calendar, page, "items")? {
                if item["deleted"] == true {
                    continue;
                }
                match Calendar::read(&item) {
                    Some(calendar) => {
                        found.all.retain(|known| known.id != calendar.id);
                        found.all.push(calendar);
                    }
                    None => found.unreadable += 1,
                }
            }
            Ok(())
        })
        .await?;
        Ok(found)
    }

    /// One calendar of the list; `None` when it is not in it.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn calendar(&self, id: &CalendarId) -> Result<Option<Calendar>, GoogleError> {
        let request = self.list(Method::GET, [id.as_str()]);
        match if_there(self.json(request).await)? {
            Some(answer) => Calendar::read(&answer).map(Some).ok_or(UNREADABLE),
            None => Ok(None),
        }
    }

    /// Puts somebody's calendar into the user's list, by its id: a colleague's is their address. `None` when
    /// there is none, or it is not shared with the user.
    ///
    /// Their events can be read without it as well ([`CalendarClient::events_in`] with that id).
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn add_calendar(&self, id: &CalendarId) -> Result<Option<Calendar>, GoogleError> {
        let request = self
            .list(Method::POST, [])
            .body(&json!({"id": id.as_str()}));
        match if_there(self.json(request).await) {
            Ok(Some(answer)) => Calendar::read(&answer).map(Some).ok_or(UNREADABLE),
            Ok(None) => Ok(None),
            Err(error) if error.kind() == my_mail_gmail::ErrorKind::AlreadyExists => {
                self.calendar(id).await
            }
            Err(error) => Err(error),
        }
    }

    /// Takes a calendar off the user's list. It stays with its owner and can be added again.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] for one of the user's own.
    pub async fn leave_calendar(&self, id: &CalendarId) -> Result<(), GoogleError> {
        let Some(calendar) = self.calendar(id).await? else {
            return Ok(());
        };
        if !calendar.rights().can_leave {
            return Err(GoogleError::InvalidInput(
                "one's own calendar cannot be taken off the list",
            ));
        }
        let request = self.list(Method::DELETE, [id.as_str()]);
        if_there(self.done(request).await).map(drop)
    }

    /// Changes how a calendar is shown in the user's list, for nobody else: ticked or not, and its colour.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn show_calendar(
        &self,
        id: &CalendarId,
        is_shown: Option<bool>,
        colour: Option<CalendarColour>,
    ) -> Result<Option<Calendar>, GoogleError> {
        let mut change = json!({});
        if let Some(is_shown) = is_shown {
            change["selected"] = json!(is_shown);
        }
        let mut request = self.list(Method::PATCH, [id.as_str()]).units(3);
        if let Some(colour) = colour {
            // "To set or change these properties, you need to specify colorRgbFormat=true."
            request = request.query("colorRgbFormat", "true");
            change["backgroundColor"] = json!(format!("#{:06x}", colour.ground & 0xff_ffff));
            change["foregroundColor"] = json!(format!("#{:06x}", colour.words & 0xff_ffff));
        }
        match if_there(self.json(request.body(&change)).await)? {
            Some(answer) => Calendar::read(&answer).map(Some).ok_or(UNREADABLE),
            None => Ok(None),
        }
    }

    /// Gives a calendar another name: one's own for everybody, somebody else's in the user's list alone.
    /// `false` when it is not in the list.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`].
    pub async fn rename_calendar(&self, id: &CalendarId, name: &str) -> Result<bool, GoogleError> {
        let name = checked_name(name)?;
        let Some(calendar) = self.calendar(id).await? else {
            return Ok(false);
        };
        let request = if calendar.rights().can_rename {
            self.service
                .request(Method::PATCH, ["calendars", id.as_str()])
                .body(&json!({"summary": name}))
        } else {
            self.list(Method::PATCH, [id.as_str()])
                .body(&json!({"summaryOverride": name}))
        };
        Ok(if_there(self.json(request.units(3)).await)?.is_some())
    }

    /// Makes a calendar of the user's own and gives its id.
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]. Google takes no id of ours here: after
    /// [`ErrorKind::OutcomeUnknown`](my_mail_gmail::ErrorKind::OutcomeUnknown) read the list and look for a
    /// calendar of that name that was not there before.
    pub async fn create_calendar(&self, name: &str, zone: &str) -> Result<CalendarId, GoogleError> {
        let zone = text::iana_name(zone).ok_or(GoogleError::InvalidInput("a zone nobody knows"))?;
        let request = self
            .service
            .request(Method::POST, ["calendars"])
            .body(&json!({"summary": checked_name(name)?, "timeZone": zone}))
            .never_twice();
        let made = object(Service::Calendar, self.json(request).await?)?;
        made.get("id")
            .and_then(Value::as_str)
            .and_then(CalendarId::new)
            .ok_or(UNREADABLE.in_doubt())
    }

    /// Deletes a calendar of the user's own with everything in it, for everybody. `false` when it was gone
    /// already.
    ///
    /// **Never the account's own calendar**: it is asked for by its own name first, and nothing is sent when
    /// the two are the same or that cannot be told. (`calendars.clear`, which would empty it, is not used
    /// anywhere.)
    ///
    /// # Errors
    ///
    /// Any [`GoogleError`]; [`GoogleError::InvalidInput`] when it is the account's own or somebody else's.
    pub async fn delete_calendar(&self, id: &CalendarId) -> Result<bool, GoogleError> {
        let refused =
            GoogleError::InvalidInput("only a further calendar of one's own can be deleted");
        let primary = self
            .calendar(&CalendarId::primary())
            .await?
            .ok_or(UNREADABLE)?;
        let is_primary = |id: &CalendarId| {
            id == &CalendarId::primary() || id.as_str().eq_ignore_ascii_case(primary.id.as_str())
        };
        if !primary.is_primary || is_primary(id) {
            return Err(refused);
        }
        let Some(calendar) = self.calendar(id).await? else {
            return Ok(false);
        };
        // The answer may be about another one than was asked for.
        if !calendar.rights().can_delete || is_primary(&calendar.id) || calendar.id != *id {
            return Err(refused);
        }
        // "Only the data owner can delete secondary calendars."
        if calendar
            .owner
            .as_ref()
            .is_some_and(|owner| address_key(owner) != address_key(primary.id.as_str()))
        {
            return Err(refused);
        }
        let request = self
            .service
            .request(Method::DELETE, ["calendars", id.as_str()]);
        Ok(if_there(self.done(request).await)?.is_some())
    }
}

fn checked_name(name: &str) -> Result<String, GoogleError> {
    let name = one_line(name, MAX_LINE);
    if name.is_empty() {
        return Err(GoogleError::InvalidInput("a calendar needs a name"));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calendar_says_what_can_be_done_with_it() {
        let calendar = |role: &str, primary: bool| {
            Calendar::read(&json!({
                "id": "team@group.calendar.example.com", "summary": "Team\nevents", "accessRole": role, "primary": primary,
                "backgroundColor": "#0088AA", "foregroundColor": "#ffffff", "timeZone": "Europe/Berlin", "selected": true,
                "conferenceProperties": {"allowedConferenceSolutionTypes": ["hangoutsMeet"]},
                "defaultReminders": [{"method": "popup", "minutes": 10}, {"method": "pigeon", "minutes": 10}]
            }))
            .unwrap()
        };
        let own = calendar("owner", false);
        assert_eq!(own.name, "Team events");
        assert_eq!(
            own.colour,
            Some(CalendarColour {
                ground: 0x0000_88aa,
                words: 0xff_ffff
            })
        );
        assert!(own.has_meet && own.is_shown && own.reminders.len() == 1);
        assert!(own.rights().can_delete && !own.rights().can_leave);
        assert!(!calendar("owner", true).rights().can_delete);
        let some = calendar("writerWithoutPrivateAccess", false).rights();
        assert!(some.can_change && !some.can_see_private && some.can_leave && !some.can_delete);
        assert!(!calendar("freeBusyReader", false).rights().can_see_details);
        let new = calendar("somethingNew", false);
        assert_eq!(new.role, Role::Reads);
        assert!(!format!("{own:?}").contains("Team"));
        for bad in [
            json!({}),
            json!([]),
            json!({"id": "a b", "accessRole": "owner"}),
            json!({"id": "a"}),
        ] {
            assert_eq!(Calendar::read(&bad), None);
        }
        let named = Calendar::read(&json!({"id": "a", "accessRole": "reader", "summary": "a", "summaryOverride": "Mine", "backgroundColor": "red"})).unwrap();
        assert_eq!(
            (named.name.as_str(), named.colour, named.zone.as_str()),
            ("Mine", None, "UTC")
        );
    }
}
