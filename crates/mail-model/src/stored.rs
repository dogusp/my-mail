//! Records and calls as text, to be stored and read back.
//!
//! The text says what it holds and in which form. One that cannot be read, of a newer form above all, is an error and
//! never a guess. What has rules of its own (ids, days, addresses) is checked when it is read, as it was when it was made.
//! The words for the states are written down here, so that renaming one in the code does not lose what is stored.

use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    AccountId, Answer, AttendeeKind, Birthday, CalendarCall, CalendarRecord, CalendarRights,
    CategoryName, ClaimedAddress, Clock, ContactCall, ContactPlaceRecord, ContactRecord, Day,
    DisplayName, EmailAddress, EventCall, EventRecord, EventTime, GroupRecord, ItemVersion,
    LocalTime, Mailbox, MeetingService, MoveCall, NewItemKey, OccurrenceKey, PlaceName, Privacy,
    RemoteCalendar, RemoteId, Rgb, ShowAs, Subject, Timestamp, Weekday, Weekdays,
};

/// The form written now. It goes up when an older version could not read a text any more, or would take it for something
/// else.
const FORM: u32 = 1;

/// Why a stored text cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum StoredError {
    /// A newer version of my-mail wrote it.
    #[error("what is stored has a form newer than this version")]
    NewerForm,
    /// It is damaged, or something else.
    #[error("what is stored cannot be read")]
    Unreadable,
}

#[derive(Serialize)]
struct Written<'a, T> {
    form: u32,
    what: &'a str,
    value: &'a T,
}

#[derive(Deserialize)]
struct Head {
    form: u32,
    what: String,
}

#[derive(Deserialize)]
struct Body<T> {
    value: T,
}

/// `value` as text, with the name of what it is and the number of its form.
///
/// # Errors
///
/// [`StoredError::Unreadable`] for a value JSON has no form for (a map whose keys are no text), which plain data is not.
pub fn write<T: Serialize>(what: &str, form: u32, value: &T) -> Result<String, StoredError> {
    serde_json::to_string(&Written { form, what, value }).map_err(|_| StoredError::Unreadable)
}

/// What [`write`] wrote under the same name, in this form or an older one.
///
/// # Errors
///
/// [`StoredError`] for anything else.
pub fn read<T: DeserializeOwned>(what: &str, form: u32, text: &str) -> Result<T, StoredError> {
    let head: Head = serde_json::from_str(text).map_err(|_| StoredError::Unreadable)?;
    if head.what != what {
        return Err(StoredError::Unreadable);
    }
    if head.form > form {
        return Err(StoredError::NewerForm);
    }
    let body: Body<T> = serde_json::from_str(text).map_err(|_| StoredError::Unreadable)?;
    Ok(body.value)
}

macro_rules! stored {
    ($($type:ident, $what:literal;)*) => {$(
        impl $type {
            /// All of it as text, to be stored. It holds what people wrote: it is in no log.
            ///
            /// # Errors
            ///
            /// None that is known; see [`stored::write`](crate::stored::write).
            pub fn to_stored(&self) -> Result<String, StoredError> {
                write($what, FORM, self)
            }

            /// What [`Self::to_stored`] wrote, equal to what it was.
            ///
            /// # Errors
            ///
            /// [`StoredError`] for anything else.
            pub fn from_stored(text: &str) -> Result<Self, StoredError> {
                read($what, FORM, text)
            }
        }
    )*};
}

stored! {
    EventRecord, "event";
    CalendarRecord, "calendar";
    EventCall, "event call";
    ContactRecord, "contact";
    GroupRecord, "contact group";
    ContactPlaceRecord, "address book";
    ContactCall, "contact call";
    MoveCall, "move call";
    CalendarCall, "calendar call";
}

/// What is text by itself, and checked by making it again.
macro_rules! texts {
    ($($type:ident: $text:expr, $make:expr;)*) => {$(
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                let text: fn(&$type) -> String = $text;
                to.serialize_str(&text(self))
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                let make: fn(&str) -> Option<$type> = $make;
                make(&String::deserialize(from)?).ok_or_else(|| D::Error::custom(stringify!($type)))
            }
        }
    )*};
}

texts! {
    RemoteId: |id| id.as_str().to_owned(), |text| text.parse().ok();
    AccountId: ToString::to_string, |text| text.parse().ok();
    ItemVersion: |version| version.as_str().to_owned(), |text| text.parse().ok();
    EmailAddress: |address| address.as_str().to_owned(), |text| text.parse().ok();
    CategoryName: |name| name.as_str().to_owned(), CategoryName::new;
    Subject: |subject| subject.as_str().to_owned(), |text| Some(Subject::new(text));
    PlaceName: |place| place.as_str().to_owned(), |text| Some(PlaceName::new(text));
    DisplayName: |name| name.as_str().to_owned(), |text| Some(DisplayName::new(text));
    ClaimedAddress: |address| address.as_str().to_owned(), |text| Some(ClaimedAddress::new(text));
    OccurrenceKey: ToString::to_string, |text| text.parse().ok();
    // `1984-02-02`, and `--02-02` where nobody knows the year.
    Birthday: |day| {
        let year = day.year().map_or_else(|| "-".to_owned(), |year| format!("{year:04}"));
        format!("{year}-{:02}-{:02}", day.month(), day.day())
    }, |text| {
        let (rest, day) = text.rsplit_once('-')?;
        let (year, month) = rest.rsplit_once('-')?;
        let year = if year == "-" { None } else { Some(year.parse().ok()?) };
        Birthday::new(year, month.parse().ok()?, day.parse().ok()?)
    };
    LocalTime: ToString::to_string, |text| match text.parse() {
        Ok(OccurrenceKey::Floating(time)) => Some(time),
        _ => None,
    };
}

/// States, each by its word.
macro_rules! words {
    ($($type:ident { $($state:ident = $word:literal,)* })*) => {$(
        impl Serialize for $type {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.serialize_str(match self {
                    $(Self::$state => $word,)*
                })
            }
        }

        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                match String::deserialize(from)?.as_str() {
                    $($word => Ok(Self::$state),)*
                    _ => Err(D::Error::custom(stringify!($type))),
                }
            }
        }
    )*};
}

words! {
    MeetingService {
        Teams = "teams",
        Zoom = "zoom",
        GoogleMeet = "google_meet",
        Webex = "webex",
        GoTo = "go_to",
    }
    ShowAs {
        Free = "free",
        Tentative = "tentative",
        Busy = "busy",
        Away = "away",
        Elsewhere = "elsewhere",
    }
    Privacy {
        Normal = "normal",
        Private = "private",
        Confidential = "confidential",
    }
    Answer {
        None = "none",
        Accepted = "accepted",
        Tentative = "tentative",
        Declined = "declined",
    }
    AttendeeKind {
        Required = "required",
        Optional = "optional",
        Resource = "resource",
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_i64(self.unix_millis())
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        i64::deserialize(from).map(Self::from_unix_millis)
    }
}

impl Serialize for Day {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_i32(self.epoch_days())
    }
}

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::from_epoch_days(i64::deserialize(from)?).ok_or_else(|| D::Error::custom("Day"))
    }
}

impl Serialize for Weekdays {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(self.iter())
    }
}

impl<'de> Deserialize<'de> for Weekdays {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(Vec::<Weekday>::deserialize(from)?.into_iter().collect())
    }
}

impl Serialize for NewItemKey {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        (self.id(), self.at()).serialize(to)
    }
}

impl<'de> Deserialize<'de> for NewItemKey {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let (id, at) = <(String, Timestamp)>::deserialize(from)?;
        Self::from_stored(&id, at).ok_or_else(|| D::Error::custom("NewItemKey"))
    }
}

impl Serialize for Mailbox {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        (&self.name, &self.address).serialize(to)
    }
}

impl<'de> Deserialize<'de> for Mailbox {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let (name, address) = Deserialize::deserialize(from)?;
        Ok(Self { name, address })
    }
}

/// [`Clock`], whose own names are the code's.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Clock", rename_all = "snake_case")]
enum ClockForm {
    Utc,
    Zone(String),
    Floating,
}

impl Serialize for Clock {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        ClockForm::serialize(self, to)
    }
}

impl<'de> Deserialize<'de> for Clock {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        ClockForm::deserialize(from)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "EventTime", rename_all = "snake_case")]
enum EventTimeForm {
    Timed {
        start: (LocalTime, Clock),
        end: (LocalTime, Clock),
    },
    AllDay {
        first: Day,
        until: Day,
    },
}

impl Serialize for EventTime {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        EventTimeForm::serialize(self, to)
    }
}

impl<'de> Deserialize<'de> for EventTime {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        EventTimeForm::deserialize(from)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "CalendarRights")]
#[allow(clippy::struct_excessive_bools, reason = "as the type it stands for")]
struct RightsForm {
    see_details: bool,
    see_private: bool,
    add: bool,
    change: bool,
    delete: bool,
    rename: bool,
    remove: bool,
}

/// [`RemoteCalendar`], for the records it is in.
#[derive(Serialize, Deserialize)]
#[serde(remote = "RemoteCalendar")]
pub(crate) struct RemoteCalendarForm {
    id: RemoteId,
    version: Option<ItemVersion>,
    name: String,
    #[serde(with = "colour")]
    colour: Option<Rgb>,
    is_main: bool,
    /// Older records don't say it: until the list is read again, none of their reminders is lost.
    #[serde(default = "yes")]
    is_own: bool,
    #[serde(with = "RightsForm")]
    rights: CalendarRights,
}

const fn yes() -> bool {
    true
}

/// A colour, as its three numbers.
pub(crate) mod colour {
    use super::{Deserialize, Deserializer, Rgb, Serialize, Serializer};

    #[allow(
        clippy::ref_option,
        clippy::trivially_copy_pass_by_ref,
        reason = "how serde calls it"
    )]
    pub(crate) fn serialize<S: Serializer>(colour: &Option<Rgb>, to: S) -> Result<S::Ok, S::Error> {
        colour.map(|Rgb(parts)| parts).serialize(to)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Rgb>, D::Error> {
        Ok(Option::<[u8; 3]>::deserialize(from)?.map(Rgb))
    }
}

/// "Nothing to change" beside "to nothing", which JSON has one word for: the outer one is a list of none or one.
pub(crate) mod twice {
    use super::{Deserialize, Deserializer, Serialize, Serializer};
    use serde::de::Error as _;

    #[allow(
        clippy::option_option,
        clippy::ref_option,
        reason = "how serde calls it"
    )]
    pub(crate) fn serialize<T: Serialize, S: Serializer>(
        value: &Option<Option<T>>,
        to: S,
    ) -> Result<S::Ok, S::Error> {
        to.collect_seq(value)
    }

    #[allow(clippy::option_option, reason = "nothing to change, or to nothing")]
    pub(crate) fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        from: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        let mut values = Vec::deserialize(from)?;
        let value = values.pop();
        if values.is_empty() {
            Ok(value)
        } else {
            Err(D::Error::custom("two values"))
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        ActsFor, CameByMail, Changeable, CutPart, Description, EventDraft, EventKind, EventSeen,
        EventWish, EventWork, FilesWish, Invited, Invitee, LostChange, MeetingService,
        NewEventFile, Online, Reminder, ReminderAt, Reminders, RepeatEnd, RepeatOn, RepeatRule,
        Repeats, Reply, SeenFile, TakenBy, Telling, TellingChoice, WhichWeek, WholeLosses,
    };

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn day(day: u8) -> Day {
        Day::new(2026, 12, day).unwrap()
    }

    fn time() -> EventTime {
        let start = LocalTime::new(day(15), 9, 48, 0).unwrap();
        let end = LocalTime::new(day(15), 7, 0, 1).unwrap();
        EventTime::Timed {
            start: (start, Clock::Zone("Europe/Berlin".to_owned())),
            end: (end, Clock::Utc),
        }
    }

    fn who() -> Mailbox {
        Mailbox {
            name: DisplayName::new("Jonas \"J\" Weber"),
            address: ClaimedAddress::new("Jonas@example.com"),
        }
    }

    fn record() -> EventRecord {
        EventRecord {
            id: "FAKE-1".parse().unwrap(),
            version: Some("\"v 1\"".parse().unwrap()),
            uid: "uid\n1".to_owned(),
            kind: EventKind::Occurrence {
                series: "FAKE-s".parse().unwrap(),
                key: OccurrenceKey::Day(day(14)),
                differs: true,
            },
            title: Subject::new("Design review"),
            description: Some(Description::Html("<p>Hi</p>\r\n".to_owned())),
            place: PlaceName::new("Room 7"),
            time: time(),
            moments: Some((at(-1), at(1))),
            zone_is_guessed: true,
            organizer: Some(who()),
            is_own: false,
            people: vec![Invited {
                who: who(),
                kind: AttendeeKind::Optional,
                answer: Answer::Tentative,
                note: "Maybe".to_owned(),
                proposes: Some((at(5), at(6))),
            }],
            unread_people: 2,
            answer: Some(Answer::None),
            wants_answer: true,
            takes_proposals: false,
            show_as: ShowAs::Elsewhere,
            privacy: Privacy::Confidential,
            categories: vec![CategoryName::new("Red").unwrap()],
            reminders: Reminders::Own(vec![
                Reminder {
                    at: ReminderAt::BeforeEnd(-5),
                    by_mail: true,
                },
                Reminder {
                    at: ReminderAt::At(at(9)),
                    by_mail: false,
                },
            ]),
            online: Online::Link {
                url: "https://meet.example.com/x".to_owned(),
                service: Some(MeetingService::GoogleMeet),
            },
            has_files: true,
            is_cancelled: false,
            is_tentative: true,
            changeable: Changeable::OwnPart,
        }
    }

    fn wish() -> EventWish {
        EventWish {
            title: Some("  Later ".to_owned()),
            description: Some(Description::Plain(String::new())),
            place: Some(String::new()),
            time: Some(EventTime::AllDay {
                first: day(15),
                until: day(17),
            }),
            repeats: Some(None),
            people: Some(vec![Invitee {
                address: "lena@example.com".parse().unwrap(),
                name: "Lena".to_owned(),
                kind: AttendeeKind::Resource,
            }]),
            show_as: Some(ShowAs::Away),
            privacy: Some(Privacy::Private),
            categories: Some(Vec::new()),
            reminder: Some(None),
            online: Some(false),
            files: Some(FilesWish {
                add: vec![NewEventFile {
                    copy: "file-1-2-3".to_owned(),
                    name: "Plan.pdf".to_owned(),
                    size: 7,
                    sha256: [9; 32],
                }],
                remove: vec!["FAKE-2".parse().unwrap()],
                seen_at: Some(OccurrenceKey::at(at(1_000)).unwrap()),
                known: vec![SeenFile {
                    id: "FAKE-2".parse().unwrap(),
                    name: "Old.pdf".to_owned(),
                    size: Some(9),
                    place: 1,
                    of: 2,
                }],
            }),
        }
    }

    fn calls() -> Vec<EventCall> {
        let seen = EventSeen {
            id: "FAKE-1".parse().unwrap(),
            occurrence: Some(OccurrenceKey::at(at(1_000)).unwrap()),
        };
        let works = [
            EventWork::Create {
                key: NewItemKey::random(at(7)),
                draft: Box::new(EventDraft {
                    time: time(),
                    says: wish(),
                }),
            },
            EventWork::Change {
                seen: seen.clone(),
                wish: Box::new(wish()),
                loses: Box::default(),
            },
            EventWork::Change {
                seen: seen.clone(),
                wish: Box::default(),
                loses: Box::default(),
            },
            EventWork::Answer {
                seen: seen.clone(),
                reply: Reply {
                    answer: Answer::Declined,
                    note: "No".to_owned(),
                    proposes: Some((at(1), at(2))),
                },
            },
            EventWork::Delete {
                seen: seen.clone(),
                note: "Sorry".to_owned(),
            },
            EventWork::Cut {
                seen: seen.clone(),
                wish: Box::new(wish()),
                key: NewItemKey::random(at(8)),
            },
            EventWork::End { seen: seen.clone() },
            EventWork::Take {
                seen: Some(seen),
                key: NewItemKey::random(at(9)),
                came: Box::new(CameByMail {
                    text: "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nEND:VCALENDAR\r\n".to_owned(),
                    delegates: vec![ActsFor {
                        who: "sam@example.org".parse().unwrap(),
                        them: "priya@example.org".parse().unwrap(),
                    }],
                }),
                from: "sam@example.org".parse().unwrap(),
                is_checked: true,
                by: TakenBy::Itself,
                answer: None,
                shown: None,
            },
            EventWork::Take {
                seen: None,
                key: NewItemKey::random(at(10)),
                came: Box::new(CameByMail {
                    text: "BEGIN:VCALENDAR\r\n".to_owned(),
                    delegates: Vec::new(),
                }),
                from: "priya@example.org".parse().unwrap(),
                is_checked: false,
                by: TakenBy::User,
                answer: Some(Reply {
                    answer: Answer::Tentative,
                    note: String::new(),
                    proposes: None,
                }),
                shown: Some(Box::new(EventDraft {
                    time: time(),
                    says: wish(),
                })),
            },
        ];
        let tellings = [
            Telling::People,
            Telling::Nobody,
            Telling::Chosen(TellingChoice::ByMail),
            Telling::Chosen(TellingChoice::Nobody),
            Telling::People,
            Telling::People,
            Telling::Nobody,
            Telling::ByServerOnly,
            Telling::People,
        ];
        works
            .into_iter()
            .zip(tellings)
            .map(|(work, telling)| EventCall {
                calendar: "c-main".parse().unwrap(),
                work,
                telling,
                at: at(11),
            })
            .collect()
    }

    /// What waited before a change could say what it takes is read as one that takes nothing, and is asked about when it does.
    #[test]
    fn what_a_change_takes_is_stored_only_when_it_takes_something() {
        let call = |loses| EventCall {
            calendar: "c-main".parse().unwrap(),
            work: EventWork::Change {
                seen: EventSeen {
                    id: "FAKE-1".parse().unwrap(),
                    occurrence: None,
                },
                wish: Box::new(wish()),
                loses: Box::new(loses),
            },
            telling: Telling::People,
            at: at(11),
        };
        let nothing = call(WholeLosses::default());
        let text = nothing.to_stored().unwrap();
        assert!(!text.contains("loses"), "{text}");
        assert_eq!(EventCall::from_stored(&text), Ok(nothing));
        let something = call(WholeLosses {
            changed: vec![LostChange {
                key: OccurrenceKey::at(at(1_000)).unwrap(),
                parts: vec![CutPart::Title, CutPart::Time],
                invited: vec![who()],
                answers: 1,
                other: vec!["sensitivity".to_owned()],
            }],
            called_off: vec![OccurrenceKey::at(at(2_000)).unwrap()],
        });
        let text = something.to_stored().unwrap();
        assert_eq!(EventCall::from_stored(&text), Ok(something));
    }

    #[test]
    fn a_wish_of_before_there_were_files_wishes_nothing_about_them() {
        let plain = EventWish {
            files: None,
            ..wish()
        };
        let text = serde_json::to_string(&plain).unwrap();
        assert!(!text.contains("files"), "{text}");
        assert_eq!(serde_json::from_str::<EventWish>(&text).unwrap(), plain);
    }

    #[test]
    fn everything_comes_back_as_it_was() {
        for call in calls() {
            let text = call.to_stored().unwrap();
            assert_eq!(EventCall::from_stored(&text), Ok(call.clone()));
            assert_eq!(
                call.work.seen().is_none(),
                matches!(
                    call.work,
                    EventWork::Create { .. } | EventWork::Take { seen: None, .. }
                )
            );
            assert_eq!(
                call.work.is_by_itself(),
                matches!(call.work, EventWork::Take { answer: None, .. })
            );
        }
        let mut other = record();
        other.kind = EventKind::Series(Repeats::OwnWay(vec!["RRULE:FREQ=DAILY".to_owned()]));
        (other.description, other.moments, other.answer) = (None, None, None);
        (other.reminders, other.online) = (Reminders::Usual, Online::Pending);
        for record in [record(), other] {
            let text = record.to_stored().unwrap();
            assert_eq!(EventRecord::from_stored(&text), Ok(record));
        }
        let calendar = CalendarRecord {
            calendar: RemoteCalendar {
                id: "c-main".parse().unwrap(),
                version: None,
                name: "Work".to_owned(),
                colour: Some(Rgb([1, 2, 255])),
                is_main: true,
                is_own: false,
                rights: CalendarRights {
                    see_details: true,
                    change: true,
                    ..CalendarRights::default()
                },
            },
            keeps_colour: true,
            usual_reminders: vec![Reminder {
                at: ReminderAt::BeforeStart(10),
                by_mail: false,
            }],
            makes_links: Some(MeetingService::Teams),
        };
        let text = calendar.to_stored().unwrap();
        assert_eq!(CalendarRecord::from_stored(&text), Ok(calendar.clone()));
        // One of before it was noted whose it is.
        let older = text.replace("\"is_own\":false,", "");
        assert_ne!(older, text);
        let older = CalendarRecord::from_stored(&older).unwrap();
        assert!(older.calendar.is_own);
        let as_now = RemoteCalendar {
            is_own: false,
            ..older.calendar
        };
        assert_eq!(as_now, calendar.calendar);
    }

    #[test]
    fn nothing_to_change_is_not_to_nothing() {
        for repeats in [
            None,
            Some(None),
            Some(Some(RepeatRule {
                every: 2,
                on: RepeatOn::MonthWeekday(WhichWeek::Last, Weekday::Friday),
                ends: RepeatEnd::On(day(31)),
            })),
            Some(Some(RepeatRule {
                every: 1,
                on: RepeatOn::Weeks {
                    days: [Weekday::Monday, Weekday::Sunday].into_iter().collect(),
                    starts: Weekday::Sunday,
                },
                ends: RepeatEnd::Never,
            })),
        ] {
            let wish = EventWish {
                repeats,
                ..EventWish::default()
            };
            let text = write("wish", 1, &wish).unwrap();
            assert_eq!(read("wish", 1, &text), Ok(wish));
        }
        let two = json!({"form": 1, "what": "wish", "value": {"repeats": [], "reminder": [5, 6]}});
        assert_eq!(
            read::<EventWish>("wish", 1, &two.to_string()),
            Err(StoredError::Unreadable)
        );
    }

    #[test]
    fn another_form_and_another_thing_are_not_guessed() {
        let text = record().to_stored().unwrap();
        let mut newer: Value = serde_json::from_str(&text).unwrap();
        (newer["form"], newer["value"]) = (json!(FORM + 1), json!("whatever it is by then"));
        assert_eq!(
            EventRecord::from_stored(&newer.to_string()),
            Err(StoredError::NewerForm)
        );
        for other in ["", "null", "{}", "{\"form\":1,\"what\":\"event\"}"] {
            assert_eq!(
                EventRecord::from_stored(other),
                Err(StoredError::Unreadable)
            );
        }
        assert_eq!(EventCall::from_stored(&text), Err(StoredError::Unreadable));
        let error = EventRecord::from_stored("{\"form\": \"Jonas\"}").unwrap_err();
        assert!(!format!("{error} {error:?}").contains("Jonas"));
    }

    #[test]
    fn what_has_rules_is_checked_again() {
        let stored: Value = serde_json::from_str(&record().to_stored().unwrap()).unwrap();
        for (pointer, value) in [
            ("/value/id", json!("a b")),
            ("/value/version", json!("")),
            ("/value/kind/occurrence/key", json!("20261332")),
            ("/value/time/timed/start/0", json!("20261215")),
            ("/value/time/timed/start/1", json!("sundial")),
            ("/value/show_as", json!("asleep")),
            ("/value/categories", json!([""])),
        ] {
            let mut stored = stored.clone();
            *stored.pointer_mut(pointer).expect(pointer) = value;
            assert_eq!(
                EventRecord::from_stored(&stored.to_string()),
                Err(StoredError::Unreadable),
                "{pointer}"
            );
        }
        assert_eq!(
            serde_json::from_value::<Day>(json!(i64::MAX)).map_err(|_| ()),
            Err(())
        );
        assert_eq!(
            serde_json::from_value::<NewItemKey>(json!(["x", 1])).map_err(|_| ()),
            Err(())
        );
    }

    /// The form is what older versions left on disk: this text may only change together with [`FORM`].
    #[test]
    fn the_words_on_disk_stay() {
        let mut call = calls().remove(3);
        call.telling = Telling::Chosen(TellingChoice::ByMail);
        let text = r#"{"form":1,"what":"event call","value":{"calendar":"c-main","work":{"answer":{"seen":{"id":"FAKE-1","occurrence":"19700101T000001Z"},"reply":{"answer":"declined","note":"No","proposes":[1,2]}}},"telling":{"chosen":"by_mail"},"at":11}}"#;
        assert_eq!(call.to_stored().unwrap(), text);
    }

    proptest! {
        #[test]
        fn any_text_is_an_answer_or_an_error(at in 0_usize..4_000, with in any::<u8>(), text in ".*") {
            let _ = EventRecord::from_stored(&text);
            let mut stored = record().to_stored().unwrap().into_bytes();
            let at = at % stored.len();
            stored[at] = with;
            if let Ok(text) = String::from_utf8(stored)
                && let Ok(record) = EventRecord::from_stored(&text)
            {
                // Whatever was read is stored the same way again.
                let again = record.to_stored().unwrap();
                prop_assert_eq!(EventRecord::from_stored(&again), Ok(record));
            }
        }
    }
}
