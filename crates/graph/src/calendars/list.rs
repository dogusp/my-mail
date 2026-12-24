//! The user's calendars and the groups they stand in: what they are called, their colours, and what may be
//! done with them.
//!
//! <https://learn.microsoft.com/graph/api/resources/calendar>, `calendargroup`, `user-list-calendars`,
//! `user-post-calendars`, `calendar-update`, `calendar-delete` (read 2026-12-23). All of it needs
//! `Calendars.ReadWrite`, which my-mail has, on work and on personal accounts.
//!
//! - A calendar somebody shared and the user accepted stands in the user's own list, with an owner who is
//!   somebody else ([`Calendar::is_shared`]). Another person's main calendar that was not accepted is read where
//!   it is: [`CalendarPlace::Colleague`].
//! - The ids of calendars do not change, but they are not among the "immutable" ones: "Container types … don't
//!   support immutable ID, but their regular IDs were already constant".
//! - `calendar: delta` exists; a list of a few calendars is read whole each time instead, which cannot go
//!   stale or expire.

use std::fmt;

use my_mail_model::EmailAddress;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

use crate::calendar::EventId;
use crate::client::{Call, GraphClient, Repeat};
use crate::error::GraphError;
use crate::folders::{MAX_ID_LEN, boolean};
use crate::messages::{self, Mailbox};
use crate::pages::{parse_object, string};
use crate::text;
use crate::tokens::AccessTokens;

/// The most calendars, or groups of them, read. Outlook shows far fewer.
const MAX_CALENDARS: usize = 1_000;
/// The longest name of a calendar or a group, in characters.
const MAX_NAME_CHARS: usize = 255;

/// The permission a colleague's calendar needs besides those my-mail signs in with. It is asked for when the
/// user opens such a calendar, and not before. Microsoft's permissions reference says
/// `AdminConsentRequired: No`; many organisations have an administrator agree all the same (`calendars/mod.rs`).
/// Microsoft does not offer it for personal accounts.
pub const SHARED_CALENDARS_PERMISSION: &str = "Calendars.ReadWrite.Shared";

macro_rules! id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// An id stored earlier with [`Self::as_str`]. `None` unless it is a non-empty id of visible ASCII
            /// characters.
            #[must_use]
            pub fn from_stored(id: &str) -> Option<Self> {
                text::identifier(id, MAX_ID_LEN).map(Self)
            }

            /// The id as text, to store it.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    };
}

id!(
    /// A calendar's id: opaque, and constant.
    CalendarId
);
id!(
    /// The id of a group of calendars: opaque, and constant.
    CalendarGroupId
);

/// Which calendar is meant, and with it in whose mailbox an event is.
///
/// `Debug` does not show a colleague's address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CalendarPlace {
    /// The user's main calendar.
    Main,
    /// One of the calendars in the user's list, shared ones that were accepted included.
    One(CalendarId),
    /// Somebody else's main calendar, read where it is, with [`SHARED_CALENDARS_PERMISSION`]. What the user may
    /// do there is what its owner gave them. Its events have ids of the owner's mailbox, which mean nothing in
    /// the user's own.
    Colleague(EmailAddress),
}

impl CalendarPlace {
    /// The permission it needs besides the usual ones.
    #[must_use]
    pub fn permission(&self) -> Option<&'static str> {
        matches!(self, Self::Colleague(_)).then_some(SHARED_CALENDARS_PERMISSION)
    }
}

/// A calendar's colour in Outlook (`calendarColor`), which has nine of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum CalendarColor {
    /// Outlook chooses.
    Auto,
    Blue,
    Green,
    Orange,
    Gray,
    Yellow,
    Teal,
    Pink,
    Brown,
    Red,
}

impl CalendarColor {
    const NAMES: [(Self, &str); 10] = [
        (Self::Auto, "auto"),
        (Self::Blue, "lightBlue"),
        (Self::Green, "lightGreen"),
        (Self::Orange, "lightOrange"),
        (Self::Gray, "lightGray"),
        (Self::Yellow, "lightYellow"),
        (Self::Teal, "lightTeal"),
        (Self::Pink, "lightPink"),
        (Self::Brown, "lightBrown"),
        (Self::Red, "lightRed"),
    ];

    fn graph_name(self) -> &'static str {
        Self::NAMES
            .iter()
            .find_map(|(color, name)| (*color == self).then_some(*name))
            .unwrap_or("auto")
    }

    /// `maxColor` (the end of Microsoft's list, no colour) and what is newer than this version are automatic.
    fn parse(name: &str) -> Self {
        Self::NAMES
            .iter()
            .find_map(|(color, known)| name.eq_ignore_ascii_case(known).then_some(*color))
            .unwrap_or(Self::Auto)
    }
}

/// Who holds a meeting online (`onlineMeetingProviderType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs, reason = "the names say it")]
pub enum OnlineMeetingProvider {
    Teams,
    SkypeForBusiness,
    Skype,
}

impl OnlineMeetingProvider {
    pub(super) fn graph_name(self) -> &'static str {
        match self {
            Self::Teams => "teamsForBusiness",
            Self::SkypeForBusiness => "skypeForBusiness",
            Self::Skype => "skypeForConsumer",
        }
    }

    /// `None` for `unknown` and for one newer than this version.
    pub(super) fn parse(value: &Value) -> Option<Self> {
        let name = value.as_str()?;
        [Self::Teams, Self::SkypeForBusiness, Self::Skype]
            .into_iter()
            .find(|provider| provider.graph_name().eq_ignore_ascii_case(name))
    }
}

/// A calendar of the user's list. `Debug` shows neither its name nor its owner.
#[derive(Clone, PartialEq, Eq)]
pub struct Calendar {
    /// Its id.
    pub id: CalendarId,
    /// Its name.
    pub name: String,
    /// Its colour in Outlook.
    pub color: CalendarColor,
    /// Its colour as red, green and blue, when the user chose one that is not among Outlook's nine.
    pub exact_color: Option<[u8; 3]>,
    /// The main calendar: where invitations arrive, and the only one Exchange counts answers in.
    pub is_main: bool,
    /// What may be done with it.
    pub rights: CalendarRights,
    /// Whose it is.
    pub owner: Option<Mailbox>,
    /// Somebody else shared it with the user.
    pub is_shared: bool,
    /// The online meetings its events can have; none when it has none to offer.
    pub online_meetings: Vec<OnlineMeetingProvider>,
    /// The one of them to use unless the user says otherwise.
    pub usual_online_meeting: Option<OnlineMeetingProvider>,
    /// Changes whenever the calendar's own properties do.
    pub change_key: Option<String>,
}

/// What the user may do with a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "four rights, each given by itself"
)]
pub struct CalendarRights {
    /// Create, change and delete events (`canEdit`).
    pub edit: bool,
    /// Share it with others (`canShare`; "only the user who created the calendar can").
    pub share: bool,
    /// See what is in private events (`canViewPrivateItems`).
    pub see_private: bool,
    /// Delete it (`isRemovable`).
    pub remove: bool,
}

impl fmt::Debug for Calendar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Calendar")
            .field("id", &self.id)
            .field("is_main", &self.is_main)
            .field("is_shared", &self.is_shared)
            .field("rights", &self.rights)
            .field("online_meetings", &self.online_meetings)
            .finish_non_exhaustive()
    }
}

/// A group of calendars ("My calendars"). `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct CalendarGroup {
    /// Its id.
    pub id: CalendarGroupId,
    /// Its name.
    pub name: String,
}

impl fmt::Debug for CalendarGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CalendarGroup")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// What to change of a calendar; what is `None` stays. `Debug` does not show the name.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CalendarChanges {
    /// Another name.
    pub name: Option<String>,
    /// Another colour in Outlook. (Microsoft has no way to set an exact one.)
    pub color: Option<CalendarColor>,
}

impl fmt::Debug for CalendarChanges {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CalendarChanges")
            .field("name", &self.name.is_some())
            .field("color", &self.color)
            .finish()
    }
}

impl<T: AccessTokens> GraphClient<T> {
    /// The address of something in a calendar: `/me/calendarView`, `/me/calendars/{id}/events`,
    /// `/users/{address}/calendar/events`.
    ///
    /// The main calendar's events are named `/me/calendar/events`: `/me/events` lists the events of every
    /// calendar.
    pub(super) fn calendar_url(&self, place: &CalendarPlace, rest: &[&str]) -> Url {
        let rest = rest.iter().copied();
        match place {
            CalendarPlace::Main => self.me(["calendar"].into_iter().chain(rest)),
            CalendarPlace::One(id) => self.me(["calendars", id.as_str()].into_iter().chain(rest)),
            CalendarPlace::Colleague(address) => {
                let mut url = self.inner.config.endpoint.base().clone();
                {
                    let Ok(mut path) = url.path_segments_mut() else {
                        unreachable!("a checked endpoint can take path segments")
                    };
                    path.pop_if_empty()
                        .extend(["users", address.as_str(), "calendar"])
                        .extend(rest);
                }
                url
            }
        }
    }

    /// The address of an event or something of it. One in a calendar of the list is asked for through that
    /// calendar, as Microsoft's guide to shared calendars does.
    pub(super) fn event_url(&self, place: &CalendarPlace, event: &EventId, rest: &[&str]) -> Url {
        let path = ["events", event.as_str()];
        let path: Vec<&str> = path.into_iter().chain(rest.iter().copied()).collect();
        match place {
            CalendarPlace::Main => self.me(path),
            CalendarPlace::One(_) | CalendarPlace::Colleague(_) => self.calendar_url(place, &path),
        }
    }

    /// Every calendar in the user's list, accepted shared ones included, in Microsoft's order.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn calendars(&self) -> Result<Vec<Calendar>, GraphError> {
        self.listed_calendars(self.me(["calendars"])).await
    }

    /// The calendars of one group.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when the group is gone.
    pub async fn calendars_in_group(
        &self,
        group: &CalendarGroupId,
    ) -> Result<Vec<Calendar>, GraphError> {
        self.listed_calendars(self.me(["calendarGroups", group.as_str(), "calendars"]))
            .await
    }

    async fn listed_calendars(&self, mut url: Url) -> Result<Vec<Calendar>, GraphError> {
        url.query_pairs_mut().append_pair("$top", "100");
        self.whole_list(url, &[], MAX_CALENDARS, parse_calendar)
            .await
    }

    /// One calendar: the main one, one of the list, or a colleague's; `None` when it does not exist (any
    /// more).
    ///
    /// Opening a colleague's calendar begins with this. "Access denied" then says that they did not share it,
    /// or that [`SHARED_CALENDARS_PERMISSION`] was not given yet; Microsoft does not tell the two apart, but the
    /// scopes of the access token do.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found".
    pub async fn calendar(&self, place: &CalendarPlace) -> Result<Option<Calendar>, GraphError> {
        let Some(answer) = self.get_item(self.calendar_url(place, &[]), &[]).await? else {
            return Ok(None);
        };
        parse_object(&answer.bytes)
            .and_then(|calendar| parse_calendar(&calendar))
            .map(Some)
            .map_err(|problem| crate::client::unexpected(answer.status, problem))
    }

    /// The groups the calendars stand in.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`].
    pub async fn calendar_groups(&self) -> Result<Vec<CalendarGroup>, GraphError> {
        self.whole_list(self.me(["calendarGroups"]), &[], MAX_CALENDARS, parse_group)
            .await
    }

    /// Creates a calendar in a group, or in the default one.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::InvalidInput`] without a usable name,
    /// [`GraphError::OutcomeUnknown`] when the answer was lost: look at [`GraphClient::calendars`] before
    /// creating it again.
    pub async fn create_calendar(
        &self,
        group: Option<&CalendarGroupId>,
        name: &str,
        color: CalendarColor,
    ) -> Result<Calendar, GraphError> {
        let url = match group {
            Some(group) => self.me(["calendarGroups", group.as_str(), "calendars"]),
            None => self.me(["calendars"]),
        };
        let mut body = json!({ "name": usable_name(name)? });
        if color != CalendarColor::Auto {
            body["color"] = json!(color.graph_name());
        }
        let call = Call::post(url, Repeat::Never).json(&body);
        self.answer(&call, parse_calendar).await
    }

    /// Changes a calendar's name or colour.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when it is gone.
    pub async fn change_calendar(
        &self,
        calendar: &CalendarId,
        changes: &CalendarChanges,
    ) -> Result<Calendar, GraphError> {
        let mut body = json!({});
        if let Some(name) = &changes.name {
            body["name"] = json!(usable_name(name)?);
        }
        if let Some(color) = changes.color {
            body["color"] = json!(color.graph_name());
        }
        let call =
            Call::patch(self.me(["calendars", calendar.as_str()]), Repeat::Harmless).json(&body);
        self.answer(&call, parse_calendar).await
    }

    /// Makes a calendar the main one, where new events go in Outlook.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when it is gone.
    pub async fn make_main_calendar(&self, calendar: &CalendarId) -> Result<Calendar, GraphError> {
        let url = self.me(["calendars", calendar.as_str()]);
        let call = Call::patch(url, Repeat::Harmless).json(&json!({ "isDefaultCalendar": true }));
        self.answer(&call, parse_calendar).await
    }

    /// Deletes a calendar with everything in it, or takes a shared one out of the list. One that is gone
    /// already is a success.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found"; [`GraphError::InvalidInput`] for the main calendar and for one
    /// Outlook does not let go ([`CalendarRights::remove`]), as it is now: another device may have made this one
    /// the main calendar. [`GraphError::CheckAgain`] when it could not leave in time after that look; ask again.
    pub async fn delete_calendar(&self, calendar: &CalendarId) -> Result<(), GraphError> {
        let call = Call::delete_checked(self.me(["calendars", calendar.as_str()]));
        let place = CalendarPlace::One(calendar.clone());
        let Some(now) = self.calendar(&place).await? else {
            return Ok(());
        };
        if now.is_main || !now.rights.remove {
            return Err(GraphError::InvalidInput("this calendar cannot be deleted"));
        }
        self.gone(&call).await
    }

    /// Creates a group of calendars.
    ///
    /// # Errors
    ///
    /// As [`GraphClient::create_calendar`].
    pub async fn create_calendar_group(&self, name: &str) -> Result<CalendarGroup, GraphError> {
        let body = json!({ "name": usable_name(name)? });
        let call = Call::post(self.me(["calendarGroups"]), Repeat::Never).json(&body);
        self.answer(&call, parse_group).await
    }

    /// Gives a group another name.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]; "not found" when it is gone.
    pub async fn rename_calendar_group(
        &self,
        group: &CalendarGroupId,
        name: &str,
    ) -> Result<CalendarGroup, GraphError> {
        let url = self.me(["calendarGroups", group.as_str()]);
        let call = Call::patch(url, Repeat::Harmless).json(&json!({ "name": usable_name(name)? }));
        self.answer(&call, parse_group).await
    }

    /// Deletes a group. Microsoft refuses the default one; what becomes of calendars in it is said nowhere, so
    /// one that still has some is not deleted.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found"; [`GraphError::InvalidInput`] when there are calendars in it;
    /// [`GraphError::CheckAgain`] when it could not leave in time after the look at that: ask again.
    pub async fn delete_calendar_group(&self, group: &CalendarGroupId) -> Result<(), GraphError> {
        let call = Call::delete_checked(self.me(["calendarGroups", group.as_str()]));
        match self.calendars_in_group(group).await {
            Ok(calendars) if calendars.is_empty() => {}
            Ok(_) => {
                return Err(GraphError::InvalidInput(
                    "a group with calendars in it is not deleted",
                ));
            }
            Err(error) if error.is_missing_item() => return Ok(()),
            Err(error) => return Err(error),
        }
        self.gone(&call).await
    }
}

fn usable_name(name: &str) -> Result<&str, GraphError> {
    let name = name.trim();
    if name.is_empty() {
        Err(GraphError::InvalidInput("a calendar needs a name"))
    } else if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        Err(GraphError::InvalidInput(
            "the calendar's name cannot be used",
        ))
    } else {
        Ok(name)
    }
}

/// `#1A73E8`, with the sign or without.
fn exact_color(text: &str) -> Option<[u8; 3]> {
    let digits = text.trim().trim_start_matches('#');
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let [_, red, green, blue] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([red, green, blue])
}

/// Reads a calendar. Only its id must be there; what may be done with it is "nothing" unless it is said.
pub(super) fn parse_calendar(value: &Value) -> Result<Calendar, &'static str> {
    let object = value.as_object().ok_or("a calendar is not an object")?;
    let flag = |name: &str| object.get(name).and_then(boolean);
    let share = flag("canShare").unwrap_or(false);
    let is_main = flag("isDefaultCalendar").unwrap_or(false);
    let provider = |name: &str| object.get(name).and_then(OnlineMeetingProvider::parse);
    Ok(Calendar {
        id: string(object, "id")
            .and_then(CalendarId::from_stored)
            .ok_or("a calendar has no usable id")?,
        name: string(object, "name")
            .map(|name| text::one_line(name, MAX_NAME_CHARS))
            .unwrap_or_default(),
        color: string(object, "color").map_or(CalendarColor::Auto, CalendarColor::parse),
        exact_color: string(object, "hexColor").and_then(exact_color),
        is_main,
        rights: CalendarRights {
            edit: flag("canEdit").unwrap_or(false),
            share,
            see_private: flag("canViewPrivateItems").unwrap_or(false),
            remove: flag("isRemovable").unwrap_or(false),
        },
        owner: object
            .get("owner")
            .and_then(|owner| messages::mailbox(&json!({ "emailAddress": owner }))),
        is_shared: flag("isSharedWithMe").unwrap_or(false),
        online_meetings: object
            .get("allowedOnlineMeetingProviders")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(OnlineMeetingProvider::parse)
            .collect(),
        usual_online_meeting: provider("defaultOnlineMeetingProvider"),
        change_key: string(object, "changeKey").and_then(|key| text::identifier(key, MAX_ID_LEN)),
    })
}

/// Reads a group of calendars.
pub(super) fn parse_group(value: &Value) -> Result<CalendarGroup, &'static str> {
    let object = value.as_object().ok_or("a group is not an object")?;
    Ok(CalendarGroup {
        id: string(object, "id")
            .and_then(CalendarGroupId::from_stored)
            .ok_or("a group of calendars has no usable id")?,
        name: string(object, "name")
            .map(|name| text::one_line(name, MAX_NAME_CHARS))
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_calendar_says_what_may_be_done_with_it() {
        let calendar = parse_calendar(&json!({
            "id": "FAKE-cal", "name": "Team\u{202e} events\n", "color": "LightTeal", "hexColor": "#1a73E8",
            "isDefaultCalendar": false, "canShare": false, "canViewPrivateItems": false, "canEdit": true,
            "isRemovable": true, "isSharedWithMe": true, "changeKey": "FAKEkey==",
            "allowedOnlineMeetingProviders": ["teamsForBusiness", "unknown", "holograms"],
            "defaultOnlineMeetingProvider": "teamsForBusiness",
            "owner": {"name": "Mara Lind", "address": "mara@example.com"}
        }))
        .unwrap();
        assert_eq!(calendar.name, "Team events");
        assert_eq!(calendar.color, CalendarColor::Teal);
        assert_eq!(calendar.exact_color, Some([0x1a, 0x73, 0xe8]));
        assert_eq!(
            calendar.rights,
            CalendarRights {
                edit: true,
                share: false,
                see_private: false,
                remove: true
            }
        );
        assert_eq!(calendar.owner.as_ref().unwrap().address, "mara@example.com");
        assert_eq!(calendar.online_meetings, [OnlineMeetingProvider::Teams]);
        assert_eq!(
            calendar.usual_online_meeting,
            Some(OnlineMeetingProvider::Teams)
        );
        assert!(calendar.is_shared && !calendar.is_main);
        let shown = format!("{calendar:?}");
        assert!(
            !shown.contains("events") && !shown.contains("mara"),
            "{shown}"
        );
    }

    #[test]
    fn what_is_not_said_is_not_allowed() {
        let bare =
            parse_calendar(&json!({"id": "FAKE", "color": "maxColor", "hexColor": ""})).unwrap();
        assert_eq!(
            bare.rights,
            CalendarRights {
                edit: false,
                share: false,
                see_private: false,
                remove: false
            }
        );
        assert_eq!((bare.color, bare.exact_color), (CalendarColor::Auto, None));
        assert!(bare.online_meetings.is_empty() && bare.usual_online_meeting.is_none());
        for (bad, problem) in [
            (json!([]), "a calendar is not an object"),
            (json!({"name": "x"}), "a calendar has no usable id"),
            (json!({"id": "a b"}), "a calendar has no usable id"),
        ] {
            assert_eq!(parse_calendar(&bad).err(), Some(problem));
        }
        assert_eq!(
            parse_group(&json!({"name": "x"})).err(),
            Some("a group of calendars has no usable id")
        );
        assert_eq!(
            parse_group(&json!(3)).err(),
            Some("a group is not an object")
        );
    }

    #[test]
    fn colours_go_to_outlook_and_back() {
        for (color, name) in CalendarColor::NAMES {
            assert_eq!(color.graph_name(), name);
            assert_eq!(CalendarColor::parse(&name.to_uppercase()), color);
        }
        for bad in ["", "#12345", "#12345g", "#1234567", "#+12345"] {
            assert_eq!(exact_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn names_are_checked_before_they_are_sent() {
        assert_eq!(usable_name("  Team events ").unwrap(), "Team events");
        for bad in ["", " \t", "a\nb", &"x".repeat(256)] {
            assert!(usable_name(bad).is_err(), "{bad:?}");
        }
    }
}
