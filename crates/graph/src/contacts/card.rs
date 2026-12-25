//! What a contact says: every field Graph has for one, read, compared and written through one table, so that none
//! can be read and then forgotten when it is written.

use std::fmt;

use my_mail_model::is_bidi_control;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::abilities::ContactLimits;
use crate::actions::check_category;
use crate::error::GraphError;
use crate::messages::{self, Mailbox};
use crate::organise::email_address;
use crate::recurrence::CalendarDate;
use crate::text;

/// The longest line kept, in characters. Outlook's own fields hold 255.
const MAX_LINE_CHARS: usize = 1_024;
/// The longest notes kept, in characters.
const MAX_NOTES_CHARS: usize = 512 * 1_024;
/// The most entries of a list kept.
const MAX_ENTRIES: usize = 256;

/// A postal address, each part empty when it is not known. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PostalAddress {
    /// Street and house number, on as many lines as they have.
    pub street: String,
    /// The city.
    pub city: String,
    /// The state or province.
    pub state: String,
    /// The postal code.
    pub postal_code: String,
    /// The country or region, in words.
    pub country: String,
}

impl PostalAddress {
    /// Whether nothing is known.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl fmt::Debug for PostalAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PostalAddress")
            .field("is_empty", &self.is_empty())
            .finish()
    }
}

/// How a field is read and written.
trait Kind: Sized {
    /// Reads it. The second says whether all of it was read: what was not must not be written over.
    fn read(value: &Value) -> (Self, bool);
    /// As Graph takes it; `null` for nothing.
    fn write(&self) -> Value;
}

/// Text on one line.
impl Kind for String {
    fn read(value: &Value) -> (Self, bool) {
        let Some(raw) = value.as_str() else {
            return (Self::new(), value.is_null());
        };
        let line = text::one_line(raw, MAX_LINE_CHARS);
        (line, raw.chars().count() <= MAX_LINE_CHARS)
    }

    fn write(&self) -> Value {
        let line = text::one_line(self, usize::MAX / 8);
        if line.is_empty() {
            Value::Null
        } else {
            json!(line)
        }
    }
}

/// Lines of text.
impl Kind for Vec<String> {
    fn read(value: &Value) -> (Self, bool) {
        let Some(raw) = value.as_array() else {
            return (Self::new(), value.is_null());
        };
        let mut is_whole = raw.len() <= MAX_ENTRIES;
        let mut lines = Self::new();
        for value in raw.iter().take(MAX_ENTRIES) {
            let (line, is_all) = String::read(value);
            is_whole &= is_all;
            if !line.is_empty() {
                lines.push(line);
            }
        }
        (lines, is_whole)
    }

    fn write(&self) -> Value {
        let lines = self.iter().map(String::write);
        Value::Array(lines.filter(|line| !line.is_null()).collect())
    }
}

/// Email addresses.
impl Kind for Vec<Mailbox> {
    fn read(value: &Value) -> (Self, bool) {
        let Some(raw) = value.as_array() else {
            return (Self::new(), value.is_null());
        };
        let known = raw
            .iter()
            .take(MAX_ENTRIES)
            // Exchange gives an empty place as an entry without an address.
            .filter(|email| {
                !email.is_null() && email["address"] != "" && !email["address"].is_null()
            });
        let known: Vec<&Value> = known.collect();
        let emails: Self = known
            .iter()
            .filter_map(|email| messages::mailbox(&json!({ "emailAddress": email })))
            .filter(|email| !email.address.is_empty())
            .collect();
        let is_whole = raw.len() <= MAX_ENTRIES && emails.len() == known.len();
        (emails, is_whole)
    }

    fn write(&self) -> Value {
        let emails = self.iter().map(|email| {
            // One that cannot be written is refused before (`ContactCard::check`).
            email_address(email).unwrap_or_else(|_| json!({ "address": email.address }))
        });
        Value::Array(emails.collect())
    }
}

/// A day, without a time.
impl Kind for Option<CalendarDate> {
    fn read(value: &Value) -> (Self, bool) {
        let date = value.as_str().and_then(CalendarDate::parse);
        (date, date.is_some() || value.is_null())
    }

    fn write(&self) -> Value {
        self.map_or(Value::Null, |date| {
            let (year, month, day) = date.year_month_day();
            // As in Microsoft's example: a day alone, though the property is called a time in UTC.
            json!(format!("{year:04}-{month:02}-{day:02}"))
        })
    }
}

/// An address. "When you update structured properties such as homeAddress, you must pass the full property set."
impl Kind for PostalAddress {
    fn read(value: &Value) -> (Self, bool) {
        let Some(object) = value.as_object() else {
            return (Self::default(), value.is_null());
        };
        let mut is_whole = true;
        let mut part = |name: &str| {
            let (text, is_all) = Lines::read(object.get(name).unwrap_or(&Value::Null));
            is_whole &= is_all;
            text.0
        };
        let address = Self {
            street: part("street"),
            city: part("city"),
            state: part("state"),
            postal_code: part("postalCode"),
            country: part("countryOrRegion"),
        };
        (address, is_whole)
    }

    fn write(&self) -> Value {
        let part = |text: &String| Lines(text.clone()).write();
        json!({
            "street": part(&self.street),
            "city": part(&self.city),
            "state": part(&self.state),
            "postalCode": part(&self.postal_code),
            "countryOrRegion": part(&self.country),
        })
    }
}

/// Text that may have several lines.
#[derive(Clone, PartialEq, Eq, Default)]
struct Lines(String);

impl Kind for Lines {
    fn read(value: &Value) -> (Self, bool) {
        let Some(raw) = value.as_str() else {
            return (Self::default(), value.is_null());
        };
        let text = many_lines(raw).chars().take(MAX_NOTES_CHARS).collect();
        (Self(text), raw.chars().count() <= MAX_NOTES_CHARS)
    }

    fn write(&self) -> Value {
        let text = many_lines(&self.0);
        if text.is_empty() {
            Value::Null
        } else {
            json!(text)
        }
    }
}

/// Text with its line breaks, and without what changes how it reads unseen.
fn many_lines(text: &str) -> String {
    let kept = |c: &char| !is_bidi_control(*c) && (!c.is_control() || matches!(c, '\n' | '\t'));
    let text: String = text.replace("\r\n", "\n").chars().filter(kept).collect();
    text.trim().to_owned()
}

macro_rules! card {
    ($($(#[$doc:meta])* $field:ident: $type:ty, $variant:ident, $name:literal;)*) => {
        /// Everything Graph lets a contact say, but its picture. Empty is not known. `Debug` shows only which fields
        /// say something.
        #[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
        pub struct ContactCard {
            $($(#[$doc])* pub $field: $type,)*
            /// The notes, on as many lines as they have.
            pub notes: String,
        }

        /// A field of a [`ContactCard`].
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[allow(missing_docs, reason = "the names are those of the card")]
        pub enum ContactField {
            $($variant,)*
            Notes,
        }

        impl ContactField {
            /// Every field.
            pub const ALL: &'static [Self] = &[$(Self::$variant,)* Self::Notes];

            /// What Graph calls it.
            pub(super) fn graph_name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                    Self::Notes => "personalNotes",
                }
            }
        }

        impl ContactCard {
            /// Reads what a contact says, and which fields could not be read whole.
            pub(super) fn read(contact: &Map<String, Value>) -> (Self, Vec<ContactField>) {
                let mut in_part = Vec::new();
                let value = |field: ContactField| contact.get(field.graph_name()).unwrap_or(&Value::Null);
                $(let ($field, is_whole) = Kind::read(value(ContactField::$variant));
                if !is_whole {
                    in_part.push(ContactField::$variant);
                })*
                let (Lines(notes), is_whole) = Kind::read(value(ContactField::Notes));
                if !is_whole {
                    in_part.push(ContactField::Notes);
                }
                (Self { $($field,)* notes }, in_part)
            }

            /// Says what `from` says in a field.
            pub(super) fn take_over(&mut self, field: ContactField, from: &Self) {
                match field {
                    $(ContactField::$variant => self.$field.clone_from(&from.$field),)*
                    ContactField::Notes => self.notes.clone_from(&from.notes),
                }
            }

            /// A field as Graph takes it.
            pub(super) fn value(&self, field: ContactField) -> Value {
                match field {
                    $(ContactField::$variant => self.$field.write(),)*
                    ContactField::Notes => Lines(self.notes.clone()).write(),
                }
            }
        }
    };
}

card! {
    /// The name shown.
    display_name: String, DisplayName, "displayName";
    /// The given name.
    given_name: String, GivenName, "givenName";
    /// The middle name.
    middle_name: String, MiddleName, "middleName";
    /// The surname.
    surname: String, Surname, "surname";
    /// What stands before the name ("Dr.").
    title: String, Title, "title";
    /// What stands after it ("Jr.").
    suffix: String, Suffix, "generation";
    /// The nickname.
    nick_name: String, NickName, "nickName";
    /// The initials.
    initials: String, Initials, "initials";
    /// The name Outlook sorts it by.
    file_as: String, FileAs, "fileAs";
    /// The given name as it is spoken, in Japanese.
    spoken_given_name: String, SpokenGivenName, "yomiGivenName";
    /// The surname as it is spoken, in Japanese.
    spoken_surname: String, SpokenSurname, "yomiSurname";
    /// The company as it is spoken, in Japanese.
    spoken_company: String, SpokenCompany, "yomiCompanyName";
    /// The company.
    company: String, Company, "companyName";
    /// The department.
    department: String, Department, "department";
    /// The job.
    job_title: String, JobTitle, "jobTitle";
    /// Where the office is.
    office: String, Office, "officeLocation";
    /// The profession.
    profession: String, Profession, "profession";
    /// The manager's name.
    manager: String, Manager, "manager";
    /// The assistant's name.
    assistant: String, Assistant, "assistantName";
    /// The company's web page, as it was typed. Not checked: it is text, not a link to open.
    home_page: String, HomePage, "businessHomePage";
    /// The email addresses, the main one first ([`ContactLimits::emails`]).
    emails: Vec<Mailbox>, Emails, "emailAddresses";
    /// Addresses for chat.
    chat_addresses: Vec<String>, ChatAddresses, "imAddresses";
    /// The phones at work.
    business_phones: Vec<String>, BusinessPhones, "businessPhones";
    /// The phones at home.
    home_phones: Vec<String>, HomePhones, "homePhones";
    /// The mobile phone; Graph has one.
    mobile_phone: String, MobilePhone, "mobilePhone";
    /// The address at work.
    business_address: PostalAddress, BusinessAddress, "businessAddress";
    /// The address at home.
    home_address: PostalAddress, HomeAddress, "homeAddress";
    /// Another address.
    other_address: PostalAddress, OtherAddress, "otherAddress";
    /// The birthday. Outlook keeps it with a year.
    birthday: Option<CalendarDate>, Birthday, "birthday";
    /// The spouse's or partner's name.
    spouse: String, Spouse, "spouseName";
    /// The children's names.
    children: Vec<String>, Children, "children";
    /// The groups the contact is in, by name: its categories.
    groups: Vec<String>, Groups, "categories";
}

impl fmt::Debug for ContactCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let empty = Self::default();
        let said = ContactField::ALL
            .iter()
            .filter(|field| self.value(**field) != empty.value(**field));
        f.debug_struct("ContactCard")
            .field("says", &said.collect::<Vec<_>>())
            .finish()
    }
}

impl ContactCard {
    /// The name Outlook makes of its parts: given name, middle name and surname.
    #[must_use]
    pub fn name_of_parts(&self) -> String {
        let parts = [&self.given_name, &self.middle_name, &self.surname];
        let parts = parts.map(|part| text::one_line(part, MAX_LINE_CHARS));
        let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        parts.join(" ")
    }

    /// The fields that say something else than in `other`.
    #[must_use]
    pub fn differences(&self, other: &Self) -> Vec<ContactField> {
        let fields = ContactField::ALL.iter().copied();
        fields
            .filter(|field| self.value(*field) != other.value(*field))
            .collect()
    }

    /// Whether these fields can be written. A list may stay longer than Outlook's limit when it was before.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidInput`], which says why.
    pub(super) fn check(&self, fields: &[ContactField], before: &Self) -> Result<(), GraphError> {
        let limits = ContactLimits::MICROSOFT;
        let too_many = |field, now: usize, before: usize, most: usize| {
            fields.contains(&field) && now > most.max(before)
        };
        let refused = |why| Err(GraphError::InvalidInput(why));
        if too_many(
            ContactField::Emails,
            self.emails.len(),
            before.emails.len(),
            limits.emails,
        ) {
            return refused("Outlook keeps no more than three email addresses");
        }
        if too_many(
            ContactField::ChatAddresses,
            self.chat_addresses.len(),
            before.chat_addresses.len(),
            limits.chat_addresses,
        ) {
            return refused("Outlook keeps no more than three addresses for chat");
        }
        if too_many(
            ContactField::BusinessPhones,
            self.business_phones.len(),
            before.business_phones.len(),
            limits.business_phones,
        ) || too_many(
            ContactField::HomePhones,
            self.home_phones.len(),
            before.home_phones.len(),
            limits.home_phones,
        ) {
            return refused("Outlook keeps no more than two phones of a kind");
        }
        if fields.contains(&ContactField::Emails) {
            for email in &self.emails {
                email_address(email)?;
            }
        }
        if fields.contains(&ContactField::Groups) {
            for group in &self.groups {
                check_category(group)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn read(contact: &Value) -> (ContactCard, Vec<ContactField>) {
        ContactCard::read(contact.as_object().unwrap())
    }

    /// Every field with something in it.
    fn full() -> Value {
        json!({
            "displayName": "Lena Fischer", "givenName": "Lena", "middleName": "M.", "surname": "Fischer",
            "title": "Dr.", "generation": "Jr.", "nickName": "Leni", "initials": "L.F.",
            "fileAs": "Fischer, Lena", "yomiGivenName": "a", "yomiSurname": "b", "yomiCompanyName": "c",
            "companyName": "Example Ltd", "department": "Platform", "jobTitle": "Platform lead",
            "officeLocation": "4/12", "profession": "Engineer", "manager": "Priya", "assistantName": "Sam",
            "businessHomePage": "https://example.com",
            "emailAddresses": [
                {"name": "Lena Fischer", "address": "lena.fischer@example.com"},
                {"name": "Lena", "address": "lena@example.net"}
            ],
            "imAddresses": ["sip:lena@example.com"], "businessPhones": ["+49 30 5550 0100"],
            "homePhones": ["+49 30 5550 0101", "+49 30 5550 0102"], "mobilePhone": "+49 30 5550 0142",
            "businessAddress": {"street": "Hafenplatz 4\nHaus B", "city": "Berlin", "state": "Berlin",
                "postalCode": "10963", "countryOrRegion": "Germany"},
            "homeAddress": {"street": "x", "city": null, "state": null, "postalCode": null,
                "countryOrRegion": null},
            "otherAddress": {"street": null, "city": "Lisbon", "state": null, "postalCode": null,
                "countryOrRegion": null},
            "birthday": "1984-02-02", "spouseName": "Tom", "children": ["Ada"],
            "categories": ["Board", "Platform team"], "personalNotes": "Prefers mornings.\nAway on Fridays."
        })
    }

    #[test]
    fn every_field_is_written_as_it_was_read() {
        let contact = full();
        let (card, in_part) = read(&contact);
        assert_eq!(in_part, []);
        assert_eq!(ContactField::ALL.len(), contact.as_object().unwrap().len());
        for field in ContactField::ALL {
            assert_eq!(card.value(*field), contact[field.graph_name()], "{field:?}");
        }
        assert_eq!(
            card.differences(&ContactCard::default()).len(),
            ContactField::ALL.len()
        );
        assert_eq!(card.name_of_parts(), "Lena M. Fischer");
    }

    #[test]
    fn each_field_is_taken_over_alone() {
        let whole = read(&full()).0;
        for field in ContactField::ALL {
            let mut card = ContactCard::default();
            card.take_over(*field, &whole);
            assert_eq!(card.differences(&ContactCard::default()), [*field]);
            assert_eq!(card.value(*field), whole.value(*field));
            card.take_over(*field, &ContactCard::default());
            assert_eq!(card, ContactCard::default(), "{field:?}");
        }
    }

    #[test]
    fn nothing_is_nothing() {
        let contact = json!({
            "displayName": null, "emailAddresses": [], "businessAddress": {}, "homePhones": null,
            "birthday": null, "personalNotes": "", "fileAs": ""
        });
        let (card, in_part) = read(&contact);
        assert_eq!((card, in_part), (ContactCard::default(), vec![]));
        let empty = ContactCard::default();
        assert_eq!(empty.value(ContactField::Surname), Value::Null);
        assert_eq!(empty.value(ContactField::Birthday), Value::Null);
        assert_eq!(empty.value(ContactField::Emails), json!([]));
        assert_eq!(empty.value(ContactField::HomeAddress)["city"], Value::Null);
        assert!(empty.home_address.is_empty());
        assert_eq!(empty.name_of_parts(), "");
    }

    #[test]
    fn what_cannot_be_read_whole_is_named() {
        use ContactField as F;
        let long = "x".repeat(MAX_LINE_CHARS + 1);
        let (card, in_part) = read(&json!({
            "surname": long, "nickName": 5, "emailAddresses": [{"address": "a\u{200b}@example.com"},
            {"address": ""}, {"name": "nobody", "address": null}, null, {"address": "b@example.com"}],
            "imAddresses": "x", "children": ["Ada", 7], "birthday": "soon", "homeAddress": "Berlin",
            "otherAddress": {"city": 5}, "personalNotes": "n".repeat(MAX_NOTES_CHARS + 1),
            "homePhones": vec!["1"; MAX_ENTRIES + 1]
        }));
        let expected = [
            F::Surname,
            F::NickName,
            F::Emails,
            F::ChatAddresses,
            F::HomePhones,
            F::HomeAddress,
            F::OtherAddress,
            F::Birthday,
            F::Children,
            F::Notes,
        ];
        assert_eq!(in_part, expected);
        assert_eq!(card.emails.len(), 1);
        assert_eq!(card.home_phones.len(), MAX_ENTRIES);
    }

    #[test]
    fn text_is_cleaned() {
        let (card, in_part) = read(&json!({
            "displayName": " Lena\u{202e}\n Fischer ", "personalNotes": "a\r\nb\u{7}\u{202e}\tc\n",
            "birthday": "1984-02-02T11:59:00Z"
        }));
        assert_eq!(in_part, []);
        assert_eq!(card.display_name, "Lena Fischer");
        assert_eq!(card.notes, "a\nb\tc");
        assert_eq!(card.birthday, CalendarDate::new(1984, 2, 2));
    }

    #[test]
    fn debug_shows_which_fields_say_something_and_nothing_of_them() {
        let shown = format!(
            "{:?} {:?}",
            read(&full()).0,
            read(&full()).0.business_address
        );
        assert!(shown.contains("Surname") && shown.contains("is_empty: false"));
        for secret in [
            "Lena", "example", "Berlin", "5550", "mornings", "1984", "Board",
        ] {
            assert!(!shown.contains(secret), "{secret} in {shown}");
        }
    }

    #[test]
    fn more_than_outlook_keeps_is_refused_unless_it_was_so() {
        let email = |n: usize| Mailbox {
            name: String::new(),
            address: format!("{n}@example.com"),
        };
        let with = |emails: usize, chats: usize, business: usize, home: usize| ContactCard {
            emails: (0..emails).map(email).collect(),
            chat_addresses: vec!["x".to_owned(); chats],
            business_phones: vec!["1".to_owned(); business],
            home_phones: vec!["1".to_owned(); home],
            ..ContactCard::default()
        };
        let before = ContactCard::default();
        with(3, 3, 2, 2).check(ContactField::ALL, &before).unwrap();
        for card in [
            with(4, 0, 0, 0),
            with(0, 4, 0, 0),
            with(0, 0, 3, 0),
            with(0, 0, 0, 3),
        ] {
            assert!(card.check(ContactField::ALL, &before).is_err());
            card.check(ContactField::ALL, &card).unwrap();
            card.check(&[ContactField::Notes], &before).unwrap();
        }
        let mut card = with(1, 0, 0, 0);
        card.emails[0].address = "nobody".to_owned() + "\u{200b}";
        assert!(card.check(&[ContactField::Emails], &before).is_err());
        card.groups = vec![" ".to_owned()];
        assert!(card.check(&[ContactField::Groups], &before).is_err());
    }

    proptest! {
        /// Whatever a server says is read, and what was read is written and read again the same.
        #[test]
        fn a_card_survives_the_way_there_and_back(
            name in ".{0,40}", notes in "(?s).{0,80}", street in "(?s).{0,40}", phone in ".{0,20}",
            days in -40_000_i64..40_000,
        ) {
            let birthday = CalendarDate::new(1970, 1, 1).unwrap().plus_days(days);
            let first = json!({
                "displayName": name, "personalNotes": notes, "homeAddress": {"street": street},
                "homePhones": [phone],
            });
            let (mut card, in_part) = read(&first);
            prop_assert_eq!(in_part, vec![]);
            card.birthday = Some(birthday);
            let fields = ContactField::ALL.iter();
            let written: Map<String, Value> = fields
                .map(|field| (field.graph_name().to_owned(), card.value(*field)))
                .collect();
            let (again, in_part) = ContactCard::read(&written);
            prop_assert_eq!(in_part, vec![]);
            prop_assert_eq!(again, card);
        }
    }
}
