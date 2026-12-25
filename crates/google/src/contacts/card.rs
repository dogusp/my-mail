//! What a contact says: every field that is read, compared and written through one table, so that none can be
//! read and then forgotten when it is written.
//!
//! "All fields specified in the updateMask will be replaced"
//! (<https://developers.google.com/people/api/rest/v1/people/updateContact>, read 2026-12-23). So a field is
//! written as the list that stands there with only what the user changed changed in it: an entry that stays
//! is sent as it came, and one that cannot be read stays too.

use std::fmt;

use my_mail_ical::{Chat, Email, Label, Name, Page, PartialDate, Phone, PostalAddress};
use my_mail_model::address_key;
use serde_json::{Map, Value, json};

use crate::text::{MAX_LINE, MAX_TEXT, line, many_lines, one_line};

/// The most entries of a list read.
const MAX_ENTRIES: usize = 500;
/// "The server returns up to 100 phones and email addresses" of a person in a list
/// (`people.connections/list`, `Person.emailAddresses[]`): with so many there may be more.
const LIST_LIMIT: usize = 100;

/// A day of the year that means something, but for the birthday. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Occasion {
    /// The day.
    pub date: PartialDate,
    /// What it is: `anniversary`, or words.
    pub kind: String,
}

/// Somebody this person is related to. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Related {
    /// Their name.
    pub name: String,
    /// What they are: `spouse`, `manager`, or words.
    pub kind: String,
}

/// A field the user made up. `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct CustomField {
    /// What it is called.
    pub name: String,
    /// What it says.
    pub value: String,
}

macro_rules! hidden {
    ($($name:ident),*) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(stringify!($name))
            }
        }
    )*};
}
hidden!(Occasion, Related, CustomField);

/// Whether an entry is the contact's own. What Google merges in from the person's profile is theirs, not the
/// user's to change ("contact … data" and "profile … data", `Source.type`).
fn is_own(entry: &Value) -> bool {
    match &entry["metadata"]["source"]["type"] {
        Value::Null => true,
        kind => kind == "CONTACT",
    }
}

/// An entry as it is sent back: without what Google adds ("Output only"). The `formattedValue` of an address is
/// not among that: "the unstructured value of the address" may be the user's, and all there is.
fn plain(entry: &Value) -> Map<String, Value> {
    let mut entry = entry.as_object().cloned().unwrap_or_default();
    let is_first = entry
        .get("metadata")
        .map(|about| about["sourcePrimary"] == true);
    entry.retain(|name, _| {
        !matches!(
            name.as_str(),
            "metadata" | "canonicalForm" | "displayNameLastFirst" | "formattedType"
        )
    });
    if is_first == Some(true) {
        entry.insert("metadata".to_owned(), json!({"sourcePrimary": true}));
    }
    entry
}

/// The entries of a field that are the contact's own.
pub(super) fn own_entries(raw: Option<&Value>) -> Vec<&Value> {
    let entries = raw.and_then(Value::as_array).into_iter().flatten();
    entries.filter(|entry| is_own(entry)).collect()
}

fn set(entry: &mut Map<String, Value>, name: &str, text: &str) {
    if text.is_empty() {
        entry.remove(name);
    } else {
        entry.insert(name.to_owned(), json!(text));
    }
}

fn is_first(entry: &Map<String, Value>) -> bool {
    entry
        .get("metadata")
        .is_some_and(|about| about["sourcePrimary"] == true)
}

fn set_first(entry: &mut Map<String, Value>, is_first: bool) {
    if is_first {
        entry.insert("metadata".to_owned(), json!({"sourcePrimary": true}));
    } else {
        entry.remove("metadata");
    }
}

/// A label as Google writes it: "the type can be custom or one of these predefined values".
const LABELS: [(Label, &str); 9] = [
    (Label::Home, "home"),
    (Label::Work, "work"),
    (Label::Mobile, "mobile"),
    (Label::Main, "main"),
    (Label::HomeFax, "homeFax"),
    (Label::WorkFax, "workFax"),
    (Label::OtherFax, "otherFax"),
    (Label::Pager, "pager"),
    (Label::Other, "other"),
];

fn read_label(entry: &Map<String, Value>) -> Label {
    let kind = line(entry, "type");
    if kind.is_empty() {
        return Label::Other;
    }
    let known = LABELS
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(&kind));
    known.map_or(Label::Custom(kind), |(label, _)| label.clone())
}

fn write_label(entry: &mut Map<String, Value>, label: &Label) {
    if read_label(entry) == *label {
        return;
    }
    let name = match label {
        Label::Custom(words) => one_line(words, MAX_LINE),
        label => LABELS
            .iter()
            .find_map(|(known, name)| (known == label).then_some((*name).to_owned()))
            .unwrap_or_default(),
    };
    set(entry, "type", &name);
}

/// An entry of a list.
trait Entry: Clone + PartialEq {
    fn read(entry: &Map<String, Value>) -> Option<Self>;
    /// Writes what it says into an entry, new or as it stood.
    fn write(&self, entry: &mut Map<String, Value>);
    /// What it is recognised by when something else about it changed.
    fn key(&self) -> String;
    fn is_empty(&self) -> bool {
        self.key().is_empty()
    }
}

fn filled(entry: &Map<String, Value>, name: &str) -> Option<String> {
    Some(line(entry, name)).filter(|text| !text.is_empty())
}

impl Entry for Email {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            address: filled(entry, "value")?,
            label: read_label(entry),
            is_preferred: is_first(entry),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        set(entry, "value", &one_line(&self.address, MAX_LINE));
        write_label(entry, &self.label);
        set_first(entry, self.is_preferred);
    }

    fn key(&self) -> String {
        address_key(&one_line(&self.address, MAX_LINE))
    }
}

impl Entry for Phone {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            number: filled(entry, "value")?,
            label: read_label(entry),
            is_preferred: is_first(entry),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        set(entry, "value", &one_line(&self.number, MAX_LINE));
        write_label(entry, &self.label);
        set_first(entry, self.is_preferred);
    }

    fn key(&self) -> String {
        let signs = self.number.chars();
        signs
            .filter(|sign| !sign.is_whitespace() && !matches!(sign, '-' | '(' | ')' | '.' | '/'))
            .collect()
    }
}

impl Entry for Page {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            address: filled(entry, "value")?,
            label: read_label(entry),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        set(entry, "value", &one_line(&self.address, MAX_LINE));
        write_label(entry, &self.label);
    }

    fn key(&self) -> String {
        one_line(&self.address, MAX_LINE)
    }
}

impl Entry for Chat {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            address: filled(entry, "username")?,
            service: line(entry, "protocol"),
            label: read_label(entry),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        set(entry, "username", &one_line(&self.address, MAX_LINE));
        set(entry, "protocol", &one_line(&self.service, MAX_LINE));
        write_label(entry, &self.label);
    }

    fn key(&self) -> String {
        one_line(&self.address, MAX_LINE)
    }
}

impl Entry for PostalAddress {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        let part = |name: &str| {
            let text = entry.get(name).and_then(Value::as_str).unwrap_or_default();
            many_lines(text)
        };
        let mut address = Self {
            po_box: part("poBox"),
            extended: part("extendedAddress"),
            street: part("streetAddress"),
            city: part("city"),
            region: part("region"),
            code: part("postalCode"),
            country: part("country"),
            label: read_label(entry),
        };
        if address.is_empty() {
            // Only as it is written on a letter.
            address.street = part("formattedValue");
        }
        (!address.is_empty()).then_some(address)
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        let known = Self::read(entry).map(|known| Self {
            label: self.label.clone(),
            ..known
        });
        if known.as_ref() == Some(self) {
            write_label(entry, &self.label);
            return;
        }
        // It would still say the old address.
        entry.remove("formattedValue");
        for (name, text) in [
            ("poBox", &self.po_box),
            ("extendedAddress", &self.extended),
            ("streetAddress", &self.street),
            ("city", &self.city),
            ("region", &self.region),
            ("postalCode", &self.code),
        ] {
            set(entry, name, &many_lines(text));
        }
        let country = many_lines(&self.country);
        if line(entry, "country") != country {
            // The code would still name the old one.
            entry.remove("countryCode");
            set(entry, "country", &country);
        }
        write_label(entry, &self.label);
    }

    fn key(&self) -> String {
        [
            &self.po_box,
            &self.extended,
            &self.street,
            &self.city,
            &self.region,
            &self.code,
            &self.country,
        ]
        .map(|part| part.trim())
        .join(" ")
        .trim()
        .to_lowercase()
    }
}

fn read_date(value: &Value) -> Option<PartialDate> {
    let part = |name: &str| value[name].as_i64().unwrap_or(0);
    let (year, month, day) = (part("year"), part("month"), part("day"));
    let (month, day) = (i8::try_from(month).ok()?, i8::try_from(day).ok()?);
    match i16::try_from(year).ok()? {
        // "0 to specify a date without a year."
        0 => PartialDate::yearly(month, day),
        year => jiff::civil::Date::new(year, month, day)
            .ok()
            .map(PartialDate::full),
    }
}

fn write_date(date: PartialDate) -> Value {
    let mut value = json!({});
    if let Some(year) = date.year() {
        value["year"] = json!(year);
    }
    if let Some((month, day)) = date.month_day() {
        value["month"] = json!(month);
        value["day"] = json!(day);
    }
    value
}

impl Entry for Occasion {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            date: read_date(entry.get("date")?)?,
            kind: line(entry, "type"),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        entry.insert("date".to_owned(), write_date(self.date));
        set(entry, "type", &one_line(&self.kind, MAX_LINE));
    }

    fn key(&self) -> String {
        write_date(self.date).to_string()
    }
}

impl Entry for Related {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            name: filled(entry, "person")?,
            kind: line(entry, "type"),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        set(entry, "person", &one_line(&self.name, MAX_LINE));
        set(entry, "type", &one_line(&self.kind, MAX_LINE));
    }

    fn key(&self) -> String {
        one_line(&self.name, MAX_LINE)
    }
}

impl Entry for CustomField {
    fn read(entry: &Map<String, Value>) -> Option<Self> {
        Some(Self {
            name: filled(entry, "key")?,
            value: line(entry, "value"),
        })
    }

    fn write(&self, entry: &mut Map<String, Value>) {
        set(entry, "key", &one_line(&self.name, MAX_LINE));
        set(entry, "value", &one_line(&self.value, MAX_LINE));
    }

    fn key(&self) -> String {
        one_line(&self.name, MAX_LINE)
    }
}

/// How a field is read and written. `raw` is what Google has for it.
trait Field: Sized {
    /// The second says whether the user can change it: not when something of it was not read.
    fn read(raw: &[&Value]) -> (Self, bool);
    fn write(&self, raw: &[&Value]) -> Vec<Value>;
}

impl<E: Entry> Field for Vec<E> {
    fn read(raw: &[&Value]) -> (Self, bool) {
        let entries = raw.iter().take(MAX_ENTRIES);
        let known = entries.filter_map(|entry| E::read(&plain(entry))).collect();
        // One that cannot be read stays when the field is written.
        (known, raw.len() <= MAX_ENTRIES)
    }

    fn write(&self, raw: &[&Value]) -> Vec<Value> {
        let mut there: Vec<(Option<E>, Map<String, Value>)> = raw
            .iter()
            .map(|entry| {
                let entry = plain(entry);
                (E::read(&entry), entry)
            })
            .collect();
        let mut written: Vec<Option<Value>> = vec![None; self.len()];
        // First what is the same, then what is recognised, then what stands in for another of its kind.
        let same = |wanted: &E, known: &E| wanted == known;
        let recognised = |wanted: &E, known: &E| wanted.key() == known.key();
        let tests: [fn(&E, &E) -> bool; 2] = [same, recognised];
        for test in tests {
            for (wanted, written) in self.iter().zip(&mut written) {
                if written.is_some() {
                    continue;
                }
                let found = there
                    .iter()
                    .position(|(known, _)| known.as_ref().is_some_and(|known| test(wanted, known)));
                if let Some(at) = found {
                    let (known, mut entry) = there.remove(at);
                    if known.as_ref() != Some(wanted) {
                        wanted.write(&mut entry);
                    }
                    *written = Some(Value::Object(entry));
                }
            }
        }
        let new = self
            .iter()
            .zip(written)
            .filter(|(wanted, written)| written.is_some() || !wanted.is_empty());
        let mut entries: Vec<Value> = new
            .map(|(wanted, written)| {
                written.unwrap_or_else(|| {
                    let mut entry = Map::new();
                    wanted.write(&mut entry);
                    Value::Object(entry)
                })
            })
            .collect();
        let unread = there.into_iter().filter(|(known, _)| known.is_none());
        entries.extend(unread.map(|(_, entry)| Value::Object(entry)));
        entries
    }
}

/// The first entry with some of its parts changed; the others stay as they are.
fn write_first(raw: &[&Value], change: impl FnOnce(&mut Map<String, Value>)) -> Vec<Value> {
    let mut entries: Vec<Map<String, Value>> = raw.iter().map(|entry| plain(entry)).collect();
    if entries.is_empty() {
        entries.push(Map::new());
    }
    change(&mut entries[0]);
    entries
        .into_iter()
        .filter(|entry| {
            entry
                .keys()
                .any(|name| name != "metadata" && name != "type" && name != "contentType")
        })
        .map(Value::Object)
        .collect()
}

fn first(raw: &[&Value]) -> Map<String, Value> {
    raw.first().map(|entry| plain(entry)).unwrap_or_default()
}

/// "The person's names. This field is a singleton for contact sources."
impl Field for Name {
    fn read(raw: &[&Value]) -> (Self, bool) {
        let entry = first(raw);
        let mut name = Self {
            given: line(&entry, "givenName"),
            middle: line(&entry, "middleName"),
            family: line(&entry, "familyName"),
            prefix: line(&entry, "honorificPrefix"),
            suffix: line(&entry, "honorificSuffix"),
        };
        if name == Self::default() {
            // Only said as a whole.
            name.given = [
                line(&entry, "unstructuredName"),
                line(&entry, "displayName"),
            ]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default();
        }
        (name, true)
    }

    fn write(&self, raw: &[&Value]) -> Vec<Value> {
        write_first(raw, |entry| {
            for (key, part) in [
                ("givenName", &self.given),
                ("middleName", &self.middle),
                ("familyName", &self.family),
                ("honorificPrefix", &self.prefix),
                ("honorificSuffix", &self.suffix),
            ] {
                set(entry, key, &one_line(part, MAX_LINE));
            }
            // Both would still say the old name.
            entry.remove("displayName");
            entry.remove("unstructuredName");
        })
    }
}

/// How a name is spoken: the same entry as the name.
#[derive(Clone, PartialEq, Eq, Default)]
struct Spoken {
    given: String,
    family: String,
}

/// Company, department and job: the first entry; a person can have more, which stay as they are.
#[derive(Clone, PartialEq, Eq, Default)]
struct Work {
    company: String,
    department: String,
    title: String,
}

impl Field for Work {
    fn read(raw: &[&Value]) -> (Self, bool) {
        let entry = first(raw);
        let work = Self {
            company: line(&entry, "name"),
            department: line(&entry, "department"),
            title: line(&entry, "title"),
        };
        (work, true)
    }

    fn write(&self, raw: &[&Value]) -> Vec<Value> {
        write_first(raw, |entry| {
            set(entry, "name", &one_line(&self.company, MAX_LINE));
            set(entry, "department", &one_line(&self.department, MAX_LINE));
            set(entry, "title", &one_line(&self.title, MAX_LINE));
        })
    }
}

/// The first nickname; others stay.
#[derive(Clone, PartialEq, Eq, Default)]
struct Nickname(String);

impl Field for Nickname {
    fn read(raw: &[&Value]) -> (Self, bool) {
        (Self(line(&first(raw), "value")), true)
    }

    fn write(&self, raw: &[&Value]) -> Vec<Value> {
        write_first(raw, |entry| {
            set(entry, "value", &one_line(&self.0, MAX_LINE));
        })
    }
}

/// "The person's biographies. This field is a singleton for contact sources."
#[derive(Clone, PartialEq, Eq, Default)]
struct Notes(String);

impl Field for Notes {
    fn read(raw: &[&Value]) -> (Self, bool) {
        let entry = first(raw);
        let text = entry
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let is_plain = entry
            .get("contentType")
            .is_none_or(|kind| kind != "TEXT_HTML");
        (
            Self(many_lines(text)),
            is_plain && text.chars().count() <= MAX_TEXT,
        )
    }

    fn write(&self, raw: &[&Value]) -> Vec<Value> {
        write_first(raw, |entry| {
            set(entry, "value", &many_lines(&self.0));
            entry.insert("contentType".to_owned(), json!("TEXT_PLAIN"));
        })
    }
}

/// "The person's birthdays. This field is a singleton for contact sources."
impl Field for Option<PartialDate> {
    fn read(raw: &[&Value]) -> (Self, bool) {
        let entry = first(raw);
        let date = entry.get("date").and_then(read_date);
        (date, date.is_some() || entry.is_empty())
    }

    fn write(&self, _: &[&Value]) -> Vec<Value> {
        // Not the words beside it (`text`): they would still say the old day.
        self.iter()
            .map(|date| json!({"date": write_date(*date)}))
            .collect()
    }
}

/// Everything my-mail reads of a contact. Empty is not known. `Debug` shows only which fields say something.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct ContactCard {
    /// The name.
    pub name: Name,
    /// The given name as it is spoken.
    pub spoken_given_name: String,
    /// The surname as it is spoken.
    pub spoken_surname: String,
    /// The nickname.
    pub nickname: String,
    /// The company.
    pub company: String,
    /// The department.
    pub department: String,
    /// The job.
    pub job_title: String,
    /// Mail addresses, each with what it is for. At most one is preferred.
    pub emails: Vec<Email>,
    /// Phone numbers.
    pub phones: Vec<Phone>,
    /// Postal addresses.
    pub addresses: Vec<PostalAddress>,
    /// Web pages, as they were typed: text, not links to open.
    pub pages: Vec<Page>,
    /// Addresses for chat.
    pub chats: Vec<Chat>,
    /// The birthday, with a year or without.
    pub birthday: Option<PartialDate>,
    /// Other days.
    pub occasions: Vec<Occasion>,
    /// Who belongs to them.
    pub related: Vec<Related>,
    /// Fields the user made up.
    pub custom: Vec<CustomField>,
    /// Notes, on as many lines as they have.
    pub notes: String,
}

/// A field of a contact as Google changes it: as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs, reason = "the names are those of the card")]
pub enum ContactField {
    /// The name, spoken too.
    Name,
    Nickname,
    /// Company, department and job.
    Work,
    Emails,
    Phones,
    Addresses,
    Pages,
    Chats,
    Birthday,
    Occasions,
    Related,
    Custom,
    Notes,
}

impl ContactField {
    /// Every field.
    pub const ALL: [Self; 13] = [
        Self::Name,
        Self::Nickname,
        Self::Work,
        Self::Emails,
        Self::Phones,
        Self::Addresses,
        Self::Pages,
        Self::Chats,
        Self::Birthday,
        Self::Occasions,
        Self::Related,
        Self::Custom,
        Self::Notes,
    ];

    /// What Google calls it, in a mask and in a person.
    #[must_use]
    pub const fn google_name(self) -> &'static str {
        match self {
            Self::Name => "names",
            Self::Nickname => "nicknames",
            Self::Work => "organizations",
            Self::Emails => "emailAddresses",
            Self::Phones => "phoneNumbers",
            Self::Addresses => "addresses",
            Self::Pages => "urls",
            Self::Chats => "imClients",
            Self::Birthday => "birthdays",
            Self::Occasions => "events",
            Self::Related => "relations",
            Self::Custom => "userDefined",
            Self::Notes => "biographies",
        }
    }
}

impl fmt::Debug for ContactCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let said = self.differences(&Self::default());
        f.debug_tuple("ContactCard").field(&said).finish()
    }
}

/// What Google has for a field, as it would be sent back.
pub(super) fn compared(person: &Map<String, Value>, field: ContactField) -> Vec<Value> {
    own_entries(person.get(field.google_name()))
        .into_iter()
        .map(|entry| Value::Object(plain(entry)))
        .collect()
}

impl ContactCard {
    /// Reads what a person of Google's says, and which fields cannot be changed as not all of them was
    /// read. `is_from_list`: Google may have left some out.
    pub(super) fn read(
        person: &Map<String, Value>,
        is_from_list: bool,
    ) -> (Self, Vec<ContactField>) {
        let raw = |field: ContactField| own_entries(person.get(field.google_name()));
        let mut in_part = Vec::new();
        for field in ContactField::ALL {
            let entries = person.get(field.google_name());
            let count = entries.and_then(Value::as_array).map(Vec::len);
            let is_odd = entries.is_some_and(|entries| !entries.is_null()) && count.is_none();
            let is_cut = is_from_list
                && matches!(field, ContactField::Emails | ContactField::Phones)
                && count >= Some(LIST_LIMIT);
            if is_odd || is_cut {
                in_part.push(field);
            }
        }
        let mut read = |field: ContactField, is_whole: bool| {
            if !is_whole && !in_part.contains(&field) {
                in_part.push(field);
            }
        };
        macro_rules! field {
            ($field:ident) => {{
                let (value, is_whole) = Field::read(&raw(ContactField::$field));
                read(ContactField::$field, is_whole);
                value
            }};
        }
        let spoken = first(&raw(ContactField::Name));
        let work: Work = field!(Work);
        let Nickname(nickname) = field!(Nickname);
        let Notes(notes) = field!(Notes);
        let card = Self {
            name: field!(Name),
            spoken_given_name: line(&spoken, "phoneticGivenName"),
            spoken_surname: line(&spoken, "phoneticFamilyName"),
            nickname,
            company: work.company,
            department: work.department,
            job_title: work.title,
            emails: field!(Emails),
            phones: field!(Phones),
            addresses: field!(Addresses),
            pages: field!(Pages),
            chats: field!(Chats),
            birthday: field!(Birthday),
            occasions: field!(Occasions),
            related: field!(Related),
            custom: field!(Custom),
            notes,
        };
        in_part.sort_unstable();
        (card, in_part)
    }

    fn spoken(&self) -> Spoken {
        Spoken {
            given: self.spoken_given_name.clone(),
            family: self.spoken_surname.clone(),
        }
    }

    fn work(&self) -> Work {
        Work {
            company: self.company.clone(),
            department: self.department.clone(),
            title: self.job_title.clone(),
        }
    }

    /// A field as Google takes it, made of what `person` has for it.
    pub(super) fn value(&self, field: ContactField, person: &Map<String, Value>) -> Vec<Value> {
        let raw = own_entries(person.get(field.google_name()));
        match field {
            ContactField::Name => {
                let named = self.name.write(&raw);
                let named: Vec<&Value> = named.iter().collect();
                write_first(&named, |entry| {
                    let spoken = self.spoken();
                    set(
                        entry,
                        "phoneticGivenName",
                        &one_line(&spoken.given, MAX_LINE),
                    );
                    set(
                        entry,
                        "phoneticFamilyName",
                        &one_line(&spoken.family, MAX_LINE),
                    );
                })
            }
            ContactField::Nickname => Nickname(self.nickname.clone()).write(&raw),
            ContactField::Work => self.work().write(&raw),
            ContactField::Emails => self.emails.write(&raw),
            ContactField::Phones => self.phones.write(&raw),
            ContactField::Addresses => self.addresses.write(&raw),
            ContactField::Pages => self.pages.write(&raw),
            ContactField::Chats => self.chats.write(&raw),
            ContactField::Birthday => self.birthday.write(&raw),
            ContactField::Occasions => self.occasions.write(&raw),
            ContactField::Related => self.related.write(&raw),
            ContactField::Custom => self.custom.write(&raw),
            ContactField::Notes => Notes(self.notes.clone()).write(&raw),
        }
    }

    /// Which fields say something else than in `other`.
    #[must_use]
    pub fn differences(&self, other: &Self) -> Vec<ContactField> {
        let is_same = |field: &ContactField| match field {
            ContactField::Name => self.name == other.name && self.spoken() == other.spoken(),
            ContactField::Nickname => self.nickname == other.nickname,
            ContactField::Work => self.work() == other.work(),
            ContactField::Emails => self.emails == other.emails,
            ContactField::Phones => self.phones == other.phones,
            ContactField::Addresses => self.addresses == other.addresses,
            ContactField::Pages => self.pages == other.pages,
            ContactField::Chats => self.chats == other.chats,
            ContactField::Birthday => self.birthday == other.birthday,
            ContactField::Occasions => self.occasions == other.occasions,
            ContactField::Related => self.related == other.related,
            ContactField::Custom => self.custom == other.custom,
            ContactField::Notes => self.notes == other.notes,
        };
        ContactField::ALL
            .into_iter()
            .filter(|field| !is_same(field))
            .collect()
    }

    /// The name to show: the person's, the nickname, the company, an address or a number.
    #[must_use]
    pub fn shown_name(&self) -> String {
        let email = self.emails.first().map(|email| email.address.clone());
        let phone = self.phones.first().map(|phone| phone.number.clone());
        [
            Some(self.name.full()),
            Some(self.nickname.clone()),
            Some(self.company.clone()),
            email,
            phone,
        ]
        .into_iter()
        .flatten()
        .find(|name| !name.is_empty())
        .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn read(person: &Value) -> ContactCard {
        ContactCard::read(person.as_object().unwrap(), false).0
    }

    fn value(card: &ContactCard, field: ContactField, person: &Value) -> Value {
        json!(card.value(field, person.as_object().unwrap()))
    }

    fn lena() -> Value {
        let own = json!({"primary": true, "source": {"type": "CONTACT", "id": "1"}});
        json!({
            "names": [{"metadata": own, "displayName": "Dr. Lena Fischer", "displayNameLastFirst": "Fischer, Lena", "givenName": "Lena",
                "familyName": "Fischer", "honorificPrefix": "Dr.", "phoneticGivenName": "Leh-na", "unstructuredName": "Dr. Lena Fischer"}],
            "nicknames": [{"metadata": own, "value": "Leni"}, {"metadata": own, "value": "L", "type": "INITIALS"}],
            "organizations": [{"metadata": own, "name": "Example Ltd", "title": "Platform lead", "costCenter": "7"},
                {"metadata": own, "name": "Rowing club"}],
            "emailAddresses": [
                {"metadata": {"source": {"type": "CONTACT", "id": "1"}, "sourcePrimary": true}, "value": "lena.fischer@example.com", "type": "work", "formattedType": "Work"},
                {"metadata": own, "value": "lena@example.net", "type": "home", "displayName": "Lena at home"},
                {"metadata": {"source": {"type": "PROFILE", "id": "9"}}, "value": "profile@example.com"},
                {"metadata": own, "type": "newer than this version"}
            ],
            "phoneNumbers": [{"metadata": own, "value": "+49 30 5550 0142", "canonicalForm": "+493055500142", "type": "mobile"}],
            "addresses": [{"metadata": own, "type": "work", "streetAddress": "Hafenplatz 4", "city": "Berlin", "postalCode": "10963",
                "country": "Germany", "countryCode": "DE", "formattedValue": "Hafenplatz 4\n10963 Berlin"}],
            "urls": [{"metadata": own, "value": "https://example.com/lena", "type": "profile"}],
            "imClients": [{"metadata": own, "username": "lena", "protocol": "jabber"}],
            "birthdays": [{"metadata": own, "date": {"month": 2, "day": 2}, "text": "2 Feb"}],
            "events": [{"metadata": own, "date": {"year": 2020, "month": 5, "day": 9}, "type": "anniversary"}],
            "relations": [{"metadata": own, "person": "Jonas", "type": "brother"}],
            "userDefined": [{"metadata": own, "key": "Shoes", "value": "39"}],
            "biographies": [{"metadata": own, "value": "Prefers mornings.\r\nAway on Fridays.", "contentType": "TEXT_PLAIN"}],
        })
    }

    #[test]
    fn every_field_is_read() {
        let (card, in_part) = ContactCard::read(lena().as_object().unwrap(), true);
        assert_eq!(in_part, []);
        assert_eq!(card.differences(&ContactCard::default()), ContactField::ALL);
        assert_eq!(card.name.full(), "Dr. Lena Fischer");
        assert_eq!(
            (card.spoken_given_name.as_str(), card.nickname.as_str()),
            ("Leh-na", "Leni")
        );
        assert_eq!(
            (card.company.as_str(), card.job_title.as_str()),
            ("Example Ltd", "Platform lead")
        );
        // Not the one of her profile, and not the one nobody can read.
        assert_eq!(card.emails.len(), 2);
        assert!(card.emails[0].is_preferred && card.emails[0].label == Label::Work);
        assert_eq!(card.phones[0].label, Label::Mobile);
        assert_eq!(card.pages[0].label, Label::Custom("profile".to_owned()));
        assert_eq!(card.birthday.unwrap().month_day(), Some((2, 2)));
        assert_eq!(card.notes, "Prefers mornings.\nAway on Fridays.");
        assert_eq!(card.shown_name(), "Dr. Lena Fischer");
        let shown = format!(
            "{card:?} {:?} {:?} {:?}",
            card.occasions, card.related, card.custom
        );
        assert!(
            !shown.contains("Lena") && !shown.contains("Jonas") && !shown.contains("39"),
            "{shown}"
        );
    }

    #[test]
    fn what_stays_is_sent_as_it_came() {
        let person = lena();
        let mut card = read(&person);
        card.emails.remove(1);
        card.emails.push(Email {
            address: "lena@example.org".to_owned(),
            label: Label::Custom("Boat".to_owned()),
            is_preferred: false,
        });
        assert_eq!(
            value(&card, ContactField::Emails, &person),
            json!([
                {"value": "lena.fischer@example.com", "type": "work", "metadata": {"sourcePrimary": true}},
                {"value": "lena@example.org", "type": "Boat"},
                {"type": "newer than this version"}
            ])
        );
        card.emails[0].label = Label::Other;
        assert_eq!(
            value(&card, ContactField::Emails, &person)[0]["type"],
            "other"
        );
        // The same address in another way is the same entry, with what my-mail doesn't know of it.
        let mut there = person.clone();
        there["emailAddresses"][0]["value"] = json!("lena@m\u{fc}nchen.example");
        let mut again = read(&there);
        again.emails.swap(0, 1);
        again.emails[1].address = "Lena@xn--mnchen-3ya.example".to_owned();
        let sent = value(&again, ContactField::Emails, &there);
        assert_eq!(sent[1]["value"], "Lena@xn--mnchen-3ya.example");
        assert_eq!(sent[1]["metadata"]["sourcePrimary"], true);
        card.name.given = "Helena".to_owned();
        assert_eq!(
            value(&card, ContactField::Name, &person),
            json!([
                {"givenName": "Helena", "familyName": "Fischer", "honorificPrefix": "Dr.", "phoneticGivenName": "Leh-na"}
            ])
        );
        card.job_title = String::new();
        assert_eq!(
            value(&card, ContactField::Work, &person),
            json!([
                {"name": "Example Ltd", "costCenter": "7"}, {"name": "Rowing club"}
            ])
        );
        card.nickname = String::new();
        assert_eq!(
            value(&card, ContactField::Nickname, &person),
            json!([{"value": "L", "type": "INITIALS"}])
        );
        card.addresses[0].street = "Hafenplatz 5".to_owned();
        let address = value(&card, ContactField::Addresses, &person);
        assert_eq!(address[0]["streetAddress"], "Hafenplatz 5");
        assert_eq!(
            address[0].get("formattedValue"),
            None,
            "it would say the old street"
        );
        card.birthday = PartialDate::yearly(2, 3);
        assert_eq!(
            value(&card, ContactField::Birthday, &person),
            json!([{"date": {"month": 2, "day": 3}}])
        );
        card.notes = String::new();
        assert_eq!(value(&card, ContactField::Notes, &person), json!([]));
        card.addresses[0].country = "Austria".to_owned();
        assert_eq!(
            value(&card, ContactField::Addresses, &person)[0].get("countryCode"),
            None
        );
    }

    #[test]
    fn what_was_not_read_whole_cannot_be_changed() {
        let many: Vec<Value> = (0..100)
            .map(|at| json!({"value": format!("a{at}@example.com")}))
            .collect();
        let person = json!({
            "emailAddresses": many, "phoneNumbers": "new form",
            "birthdays": [{"text": "in spring"}], "biographies": [{"value": "<b>x</b>", "contentType": "TEXT_HTML"}]
        });
        let person = person.as_object().unwrap();
        let (_, in_part) = ContactCard::read(person, true);
        assert_eq!(
            in_part,
            [
                ContactField::Emails,
                ContactField::Phones,
                ContactField::Birthday,
                ContactField::Notes
            ]
        );
        let (card, in_part) = ContactCard::read(person, false);
        assert!(!in_part.contains(&ContactField::Emails) && card.emails.len() == 100);
    }

    #[test]
    fn a_name_said_only_as_a_whole_is_shown() {
        let card = read(&json!({"names": [{"unstructuredName": "Green Line Travel"}]}));
        assert_eq!(card.shown_name(), "Green Line Travel");
        assert_eq!(
            read(&json!({"phoneNumbers": [{"value": "+44 1"}]})).shown_name(),
            "+44 1"
        );
        assert_eq!(ContactCard::default().shown_name(), "");
    }

    proptest! {
        /// Whatever an entry says: unchanged it is sent as it came, and none is lost.
        #[test]
        fn nothing_is_lost(entries in prop::collection::vec(prop::collection::btree_map(
            prop::sample::select(vec!["value", "type", "displayName", "new"]), "[ -~]{0,8}", 0..4), 0..6), taken in 0_usize..6) {
            let person = json!({"emailAddresses": entries});
            let mut card = read(&person);
            let sent = value(&card, ContactField::Emails, &person);
            let sorted = |list: &Value| {
                let mut list: Vec<String> = list.as_array().unwrap().iter().map(Value::to_string).collect();
                list.sort();
                list
            };
            prop_assert_eq!(sorted(&sent), sorted(&person["emailAddresses"]));
            if taken < card.emails.len() {
                card.emails.remove(taken);
                let sent = value(&card, ContactField::Emails, &person);
                prop_assert_eq!(sent.as_array().unwrap().len(), entries.len() - 1);
            }
        }
    }
}
