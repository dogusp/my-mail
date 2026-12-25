//! A contact and a group of contacts as they are shown, what is wished of one, and what a round of changes or a call says
//! about them: the same for Microsoft, Google and `CardDAV` servers.
//!
//! What a contact says beside this (a spouse, how a name is spoken, a picture) is in its [`Kept`] text, stays at the server as
//! it is, and is never lost by a change.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Birthday, ContactLabel, Kept, NewItemKey, RemoteId, Timestamp};

/// Types that say something about a person: `Debug` names them and shows nothing.
macro_rules! hidden {
    ($($type:ident),*) => {$(
        impl fmt::Debug for $type {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.debug_struct(stringify!($type)).finish_non_exhaustive()
            }
        }
    )*};
}
hidden!(
    PersonName,
    ContactEmail,
    ContactPhone,
    ContactPostal,
    ContactPage,
    ContactChat,
    ContactDay
);

/// A name in its parts, each empty when there is none.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PersonName {
    /// The first name.
    pub given: String,
    /// What stands between the two.
    pub middle: String,
    /// The last name.
    pub family: String,
    /// What stands before the name ("Dr.").
    pub prefix: String,
    /// What stands after it ("Jr.").
    pub suffix: String,
}

impl PersonName {
    /// First, middle and last name in one line; empty when there is none of them.
    #[must_use]
    pub fn full(&self) -> String {
        let parts = [&self.given, &self.middle, &self.family];
        let parts = parts.map(|part| part.trim());
        let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" ")
    }
}

/// An email address of a contact: as somebody typed it, so not always one that can be written to.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactEmail {
    /// The address.
    pub address: String,
    /// What it is for. Always [`ContactLabel::Other`] where a server keeps none
    /// ([`ContactAbilities::kinds_of_email`](crate::ContactAbilities::kinds_of_email)).
    pub label: ContactLabel,
    /// It is the one to write to. Where none is, that is the first.
    pub is_preferred: bool,
}

/// A phone number of a contact, as somebody typed it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPhone {
    /// The number.
    pub number: String,
    /// What it is for.
    pub label: ContactLabel,
    /// It is the one to call.
    pub is_preferred: bool,
}

/// A postal address. Parts can have several lines.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPostal {
    /// The post office box.
    pub po_box: String,
    /// Flat, floor.
    pub extended: String,
    /// Street and number.
    pub street: String,
    /// The city.
    pub city: String,
    /// The state or province.
    pub region: String,
    /// The postal code.
    pub code: String,
    /// The country.
    pub country: String,
    /// What it is for.
    pub label: ContactLabel,
}

/// A page on the web: text somebody typed, not checked and never opened by itself.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPage {
    /// Its address.
    pub address: String,
    /// What it is.
    pub label: ContactLabel,
}

/// Where somebody is reached by chat.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactChat {
    /// The name or address there.
    pub address: String,
    /// The service, in the server's word; empty where it is not said.
    pub service: String,
    /// What it is for.
    pub label: ContactLabel,
}

/// What a contact says about a birthday.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactDay {
    /// Nothing.
    #[default]
    Unsaid,
    /// A day.
    Day(Birthday),
    /// Something else, in words: "1984", "around 1800".
    Words(String),
}

macro_rules! card {
    ($($(#[$doc:meta])* $field:ident: $type:ty, $name:ident;)*) => {
        /// What a contact says, as far as my-mail shows it. Text is cleaned for showing. `Debug` tells only which fields say
        /// something.
        #[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
        pub struct ContactCard {
            $($(#[$doc])* pub $field: $type,)*
        }

        /// What is to be different about a contact: `None` leaves a field as it is. A list is wished as a whole.
        #[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
        pub struct ContactWish {
            $($(#[$doc])* pub $field: Option<$type>,)*
        }

        /// A field of a [`ContactCard`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        #[allow(missing_docs, reason = "the names are those of the card")]
        pub enum ContactField {
            $($name,)*
        }

        impl ContactField {
            /// Every field.
            pub const ALL: [Self; [$(stringify!($name)),*].len()] = [$(Self::$name,)*];
        }

        impl ContactCard {
            /// The fields that say something else than in `other`.
            #[must_use]
            pub fn differences(&self, other: &Self) -> Vec<ContactField> {
                let mut fields = Vec::new();
                $(if self.$field != other.$field {
                    fields.push(ContactField::$name);
                })*
                fields
            }

            /// The same with what is wished.
            #[must_use]
            pub fn with(&self, wish: &ContactWish) -> Self {
                Self {
                    $($field: wish.$field.as_ref().unwrap_or(&self.$field).clone(),)*
                }
            }
        }

        impl ContactWish {
            /// The fields that are to be different.
            #[must_use]
            pub fn fields(&self) -> Vec<ContactField> {
                let mut fields = Vec::new();
                $(if self.$field.is_some() {
                    fields.push(ContactField::$name);
                })*
                fields
            }

            /// The same without these fields.
            #[must_use]
            pub fn without(&self, fields: &[ContactField]) -> Self {
                Self {
                    $($field: self.$field.clone().filter(|_| !fields.contains(&ContactField::$name)),)*
                }
            }

            /// What of it is not so already.
            #[must_use]
            pub fn beyond(&self, now: &ContactCard) -> Self {
                Self {
                    $($field: self.$field.clone().filter(|wished| *wished != now.$field),)*
                }
            }

            /// All that a card says, as a wish.
            #[must_use]
            pub fn all_of(card: &ContactCard) -> Self {
                let nothing = ContactCard::default();
                Self {
                    $($field: (card.$field != nothing.$field).then(|| card.$field.clone()),)*
                }
            }
        }
    };
}

card! {
    /// The name.
    name: PersonName, Name;
    /// The nickname.
    nickname: String, Nickname;
    /// The company.
    company: String, Company;
    /// The department.
    department: String, Department;
    /// The job.
    job_title: String, JobTitle;
    /// The email addresses.
    emails: Vec<ContactEmail>, Emails;
    /// The phone numbers.
    phones: Vec<ContactPhone>, Phones;
    /// The postal addresses.
    addresses: Vec<ContactPostal>, Addresses;
    /// The web pages.
    pages: Vec<ContactPage>, Pages;
    /// Where to chat.
    chats: Vec<ContactChat>, Chats;
    /// The birthday.
    birthday: ContactDay, Birthday;
    /// The notes, on as many lines as they have.
    notes: String, Notes;
}

impl fmt::Debug for ContactCard {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let said = self.differences(&Self::default());
        formatter.debug_tuple("ContactCard").field(&said).finish()
    }
}

impl fmt::Debug for ContactWish {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields = self.fields();
        formatter.debug_tuple("ContactWish").field(&fields).finish()
    }
}

impl ContactCard {
    /// What a contact is shown as when nobody said it: the name, or what there is instead of one.
    #[must_use]
    pub fn shown_name(&self) -> String {
        let full = self.name.full();
        let email = self.emails.first().map(|email| email.address.as_str());
        let phone = self.phones.first().map(|phone| phone.number.as_str());
        let all = [
            full.as_str(),
            &self.nickname,
            &self.company,
            email.unwrap_or_default(),
            phone.unwrap_or_default(),
        ];
        let first = all.into_iter().find(|name| !name.trim().is_empty());
        first.unwrap_or_default().to_owned()
    }

    /// Whether it has neither a name nor an email address or a phone number: nobody could find it again.
    #[must_use]
    pub fn is_nobody(&self) -> bool {
        self.shown_name().is_empty()
    }
}

impl ContactWish {
    /// Whether nothing is to be different.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Which of the wished fields somebody else changed since the user saw the contact, to something that is not wished
    /// either.
    #[must_use]
    pub fn in_the_way(&self, seen: &ContactCard, now: &ContactCard) -> Vec<ContactField> {
        let changed = seen.differences(now);
        let missing = now.with(self).differences(now);
        let is_both = |field: &ContactField| changed.contains(field) && missing.contains(field);
        self.fields().into_iter().filter(is_both).collect()
    }
}

/// Which group. `Debug` shows no name.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKey {
    /// One of its own, with an id.
    Item(RemoteId),
    /// One that is only a name on each contact in it: it is there as long as somebody is.
    Name(String),
}

impl fmt::Debug for GroupKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Item(_) => "Item",
            Self::Name(_) => "Name",
        })
    }
}

/// A contact. `Debug` shows nothing of who it is.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRecord {
    /// Its id.
    pub id: RemoteId,
    /// What groups with an id know it by, where that is not its id ([`GroupMember::Contact`]).
    pub uid: Option<String>,
    /// The name it is shown with, as its server has it.
    pub shown_name: String,
    /// What it says.
    pub card: ContactCard,
    /// The groups it says it is in. At some servers the group says it instead ([`GroupRecord::members`]).
    pub groups: Vec<GroupKey>,
    /// It is a favourite at the server; never where the server keeps none
    /// ([`ContactAbilities::favourites`](crate::ContactAbilities::favourites)).
    pub is_favourite: bool,
    /// These fields were not read whole. They are shown as far as they are known, and cannot be changed before the contact was
    /// read by itself; some not even then.
    pub in_part: Vec<ContactField>,
    /// What is said a second time where [`Self::card`] has room for one: another note, another company. It is shown and cannot
    /// be changed here; a change of the first leaves it as it is, and once the first is cleared the next takes its place.
    #[serde(default)]
    pub more: Vec<ContactMore>,
    /// When it was written last, **only where a server's lists lag behind** what was written: one that is older than what is
    /// stored is an old one and is not taken.
    pub written_at: Option<Timestamp>,
}

impl fmt::Debug for ContactRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ContactRecord")
            .field("card", &self.card)
            .field("groups", &self.groups)
            .field("is_favourite", &self.is_favourite)
            .field("in_part", &self.in_part)
            .field("more", &self.more)
            .finish_non_exhaustive()
    }
}

/// Something a contact says beside its card. `Debug` shows only what kind of thing.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactMore {
    /// What it is another of.
    pub field: ContactField,
    /// What it says.
    pub text: String,
}

impl fmt::Debug for ContactMore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "ContactMore({:?})", self.field)
    }
}

/// A contact with what is kept of it, stored together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredContact {
    /// What is shown.
    pub contact: ContactRecord,
    /// What a change is made from.
    pub kept: Kept,
}

/// Somebody in a group that names its members. `Debug` shows nothing about them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupMember {
    /// The contact with this [`ContactRecord::uid`]. It can come later than its group, or be gone.
    Contact(String),
    /// Somebody without a contact, by their address.
    Address(String),
    /// Something my-mail does not know. It is kept.
    Unknown,
}

impl fmt::Debug for GroupMember {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Contact(_) => "Contact",
            Self::Address(_) => "Address",
            Self::Unknown => "Unknown",
        })
    }
}

/// A group with an id of its own. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRecord {
    /// Its id.
    pub id: RemoteId,
    /// Its name.
    pub name: String,
    /// Who is in it, where the group says so; `None` where each contact does ([`ContactRecord::groups`]).
    pub members: Option<Vec<GroupMember>>,
}

impl fmt::Debug for GroupRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let members = self.members.as_ref().map(Vec::len);
        formatter
            .debug_struct("GroupRecord")
            .field("id", &self.id)
            .field("members", &members)
            .finish_non_exhaustive()
    }
}

/// What a round of changes or a call says about contacts and groups, in the order it is stored. What is said about an id takes
/// the place of whatever was stored under it, be it a contact or a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactNews {
    /// A contact is new or different; this is all of it.
    Contact(Box<StoredContact>),
    /// A group is new or different.
    Group(Box<GroupRecord>),
    /// These are all the groups with an id there are: others are gone.
    AllGroups(Vec<GroupRecord>),
    /// A contact or a group is gone. The people of a group stay.
    Removed(RemoteId),
    /// A contact has another id from now on. What is only on this computer goes with it. When nothing is stored under the old
    /// one, this says nothing.
    Renamed {
        /// The one it had.
        from: RemoteId,
        /// The one it has.
        to: RemoteId,
    },
    /// It is there and could not be read. What is stored of it is old and is kept.
    Unreadable(RemoteId),
    /// These joined a group and left it; all else about them is as it was.
    Members {
        /// The group.
        group: GroupKey,
        /// Who is in it now.
        joined: Vec<RemoteId>,
        /// Who is not in it any more.
        left: Vec<RemoteId>,
    },
    /// A contact is a favourite now, or not one any more.
    Favourite {
        /// Which.
        id: RemoteId,
        /// Whether it is one.
        is_favourite: bool,
    },
}

/// What the user may do in an address book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactRights {
    /// Add contacts.
    pub add: bool,
    /// Change them.
    pub change: bool,
    /// Delete them.
    pub delete: bool,
}

/// An address book, or a folder of contacts. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactPlaceRecord {
    /// Its id.
    pub id: RemoteId,
    /// Its name; empty where the server has none for it, as for an account's only one.
    pub name: String,
    /// New contacts go there.
    pub is_main: bool,
    /// What the user may do in it.
    pub rights: ContactRights,
}

impl fmt::Debug for ContactPlaceRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ContactPlaceRecord")
            .field("id", &self.id)
            .field("is_main", &self.is_main)
            .field("rights", &self.rights)
            .finish_non_exhaustive()
    }
}

/// One thing to be written to an address book, as one value: stored before the first call, and **the same value handed in again
/// is the same call**. [`ContactWork::Change`] and [`ContactWork::Delete`] go with the [`Kept`] text of the contact as the user
/// saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactCall {
    /// The address book.
    pub place: RemoteId,
    /// What is to be done.
    pub work: ContactWork,
    /// When the user asked for it.
    pub at: Timestamp,
}

/// Somebody who joins or leaves a group.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// The address book it is in, which can be another one than the group's.
    pub place: RemoteId,
    /// The contact.
    pub id: RemoteId,
    /// Its [`ContactRecord::uid`].
    pub uid: Option<String>,
}

impl fmt::Debug for Member {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Member")
    }
}

/// What is to be done with contacts and groups. `Debug` shows no names.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactWork {
    /// Make a contact.
    Create {
        /// What it is made under.
        key: NewItemKey,
        /// What it says.
        card: Box<ContactCard>,
        /// The groups it is put into.
        groups: Vec<GroupKey>,
    },
    /// Change one.
    Change {
        /// Which.
        id: RemoteId,
        /// To what.
        wish: Box<ContactWish>,
    },
    /// Delete one.
    Delete {
        /// Which.
        id: RemoteId,
    },
    /// Make one a favourite, or not one any more.
    Favourite {
        /// Which.
        id: RemoteId,
        /// Whether it is to be one.
        is_favourite: bool,
    },
    /// Make a group with an id. One that is a name is made by joining it.
    CreateGroup {
        /// What it is made under.
        key: NewItemKey,
        /// Its name.
        name: String,
        /// Who is in it.
        members: Vec<Member>,
    },
    /// Give a group another name.
    RenameGroup {
        /// Which.
        group: GroupKey,
        /// The name the user saw.
        from: String,
        /// The new one.
        to: String,
        /// Who is in it: a group that is a name is changed at each of them.
        members: Vec<Member>,
    },
    /// Delete a group. The people in it stay.
    DeleteGroup {
        /// Which.
        group: GroupKey,
        /// Who is in it, as with [`Self::RenameGroup`].
        members: Vec<Member>,
    },
    /// Put people into a group and take others out.
    ChangeMembers {
        /// Which.
        group: GroupKey,
        /// Who joins.
        join: Vec<Member>,
        /// Who leaves.
        leave: Vec<Member>,
    },
}

impl ContactWork {
    /// The contact a kept text has to go with, if there is one.
    #[must_use]
    pub const fn seen(&self) -> Option<&RemoteId> {
        match self {
            Self::Change { id, .. } | Self::Delete { id } => Some(id),
            _ => None,
        }
    }
}

impl fmt::Debug for ContactWork {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create { card, groups, .. } => formatter
                .debug_struct("Create")
                .field("card", card)
                .field("groups", groups)
                .finish_non_exhaustive(),
            Self::Change { wish, .. } => formatter.debug_tuple("Change").field(wish).finish(),
            Self::Delete { .. } => formatter.write_str("Delete"),
            Self::Favourite { is_favourite, .. } => {
                write!(formatter, "Favourite({is_favourite})")
            }
            Self::CreateGroup { members, .. } => {
                write!(formatter, "CreateGroup({})", members.len())
            }
            Self::RenameGroup { group, .. } => write!(formatter, "RenameGroup({group:?})"),
            Self::DeleteGroup { group, .. } => write!(formatter, "DeleteGroup({group:?})"),
            Self::ChangeMembers { group, join, leave } => {
                let (join, leave) = (join.len(), leave.len());
                write!(formatter, "ChangeMembers({group:?}, +{join}, -{leave})")
            }
        }
    }
}

/// What was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactSaved {
    /// How it is now.
    pub news: Vec<ContactNews>,
    /// The server has it just as it was wished.
    pub is_as_wished: bool,
    /// Of the people who were to join or leave a group, or to be changed with it, these are not there any more, or not under this id.
    pub missing: Vec<RemoteId>,
}

/// How a call ended. When nobody knows, that is an error and not one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactOutcome {
    /// It is done.
    Done(ContactSaved),
    /// Nothing was written: somebody changed the same since the user saw it.
    ChangedElsewhere {
        /// What it is now. "Keep mine" is the same wish as a new call, from this one's kept text.
        news: Vec<ContactNews>,
        /// The fields in question; none for a group, whose name it is.
        fields: Vec<ContactField>,
    },
    /// Nothing was written: it is not there any more. Of a deletion only where a contact can get another id at any time: it may be there
    /// under that one, which the server's next lists say.
    Gone,
}

/// Somebody of the organisation, as its directory has them. It is not stored. `Debug` shows nothing about them.
#[derive(Clone, PartialEq, Eq)]
pub struct DirectoryPerson {
    /// Their name.
    pub name: String,
    /// What "Save as a contact" begins with: name, addresses, and whatever else the directory says.
    pub card: ContactCard,
}

impl fmt::Debug for DirectoryPerson {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("DirectoryPerson")
    }
}

/// What a search of the directory found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryAnswer {
    /// Those found, in the server's order.
    pub people: Vec<DirectoryPerson>,
    /// There are more: a longer search finds them.
    pub is_cut: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn email(address: &str) -> ContactEmail {
        ContactEmail {
            address: address.to_owned(),
            label: ContactLabel::Work,
            is_preferred: false,
        }
    }

    fn lena() -> ContactCard {
        ContactCard {
            name: PersonName {
                given: "Lena".to_owned(),
                family: "Fischer".to_owned(),
                ..PersonName::default()
            },
            company: "Example Ltd".to_owned(),
            emails: vec![email("lena@example.com")],
            ..ContactCard::default()
        }
    }

    #[test]
    fn a_wish_changes_what_it_names_and_nothing_else() {
        let wish = ContactWish {
            company: Some(String::new()),
            job_title: Some("Lead".to_owned()),
            ..ContactWish::default()
        };
        let now = lena().with(&wish);
        assert_eq!(
            wish.fields(),
            [ContactField::Company, ContactField::JobTitle]
        );
        assert_eq!(now.differences(&lena()), wish.fields());
        assert_eq!((now.name, now.emails), (lena().name, lena().emails));
        assert!(ContactWish::default().is_empty() && !wish.is_empty());
        assert_eq!(wish.beyond(&lena()), wish);
        assert!(wish.beyond(&lena().with(&wish)).is_empty());
        assert_eq!(ContactField::ALL.len(), 12);
        assert_eq!(
            ContactCard::default().with(&ContactWish::all_of(&lena())),
            lena()
        );
    }

    #[test]
    fn only_the_same_field_changed_to_something_else_is_in_the_way() {
        let wish = |company: &str| ContactWish {
            company: Some(company.to_owned()),
            ..ContactWish::default()
        };
        let mut now = lena();
        now.job_title = "Lead".to_owned();
        assert_eq!(wish("Other").in_the_way(&lena(), &now), []);
        now.company = "Third".to_owned();
        let company = [ContactField::Company];
        assert_eq!(wish("Other").in_the_way(&lena(), &now), company);
        assert_eq!(wish("Third").in_the_way(&lena(), &now), []);
    }

    #[test]
    fn a_contact_is_shown_as_what_there_is() {
        let mut card = lena();
        assert_eq!(card.shown_name(), "Lena Fischer");
        card.name = PersonName::default();
        assert_eq!(card.shown_name(), "Example Ltd");
        card.company = " ".to_owned();
        assert_eq!(card.shown_name(), "lena@example.com");
        card.emails.clear();
        assert_eq!((card.shown_name().as_str(), card.is_nobody()), ("", true));
        card.notes = "x".to_owned();
        assert!(card.is_nobody());
    }

    #[test]
    fn debug_shows_nothing_of_a_person() {
        let id: RemoteId = "people/c1".parse().unwrap();
        let group = GroupKey::Name("Board".to_owned());
        let member = Member {
            place: id.clone(),
            id: id.clone(),
            uid: Some("lena-uid".to_owned()),
        };
        let at = Timestamp::from_unix_millis(0);
        let all = [
            format!("{:?}", ContactWish::all_of(&lena())),
            format!("{:?} {:?} {:?}", lena(), lena().name, lena().emails),
            format!("{:?}", ContactDay::Words("Lena".to_owned())),
            format!(
                "{:?}",
                ContactRecord {
                    id: id.clone(),
                    uid: Some("lena-uid".to_owned()),
                    shown_name: "Lena Fischer".to_owned(),
                    card: lena(),
                    groups: vec![group.clone()],
                    is_favourite: true,
                    in_part: vec![ContactField::Emails],
                    more: vec![ContactMore {
                        field: ContactField::Notes,
                        text: "Lena".to_owned(),
                    }],
                    written_at: None,
                }
            ),
            format!(
                "{:?}",
                [
                    ContactWork::Create {
                        key: NewItemKey::random(at),
                        card: Box::new(lena()),
                        groups: vec![group.clone()],
                    },
                    ContactWork::Delete { id: id.clone() },
                    ContactWork::RenameGroup {
                        group: group.clone(),
                        from: "Board".to_owned(),
                        to: "Lena".to_owned(),
                        members: vec![member.clone()],
                    },
                    ContactWork::ChangeMembers {
                        group,
                        join: vec![member],
                        leave: Vec::new(),
                    },
                ]
            ),
            format!(
                "{:?}",
                GroupRecord {
                    id,
                    name: "Board".to_owned(),
                    members: Some(vec![GroupMember::Address("lena@example.com".to_owned())]),
                }
            ),
        ];
        for shown in all {
            let shown = shown.to_lowercase();
            for word in ["lena", "fischer", "board", "example"] {
                assert!(!shown.contains(word), "{shown}");
            }
        }
    }
}
