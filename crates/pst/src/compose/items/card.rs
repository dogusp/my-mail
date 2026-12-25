//! Contacts and lists of them ([MS-OXOCNTC]) as vCard 3.0, which every address book reads.

use std::io::{Read, Seek};

use my_mail_ical::{
    CardDate, CardVersion, Chat, Contact, Email, Label, Member, Name, Page, PartialDate, Phone,
    PostalAddress,
};
use my_mail_model::address_key;

use super::bytes::Bytes;
use super::event::{day_is_doubtful, day_of};
use super::{Attached, Id, MODIFIED, Reader, moment, with_lines};
use crate::LossKind;
use crate::compose::id::SENSITIVITY;
use crate::compose::people::Person;
use crate::entry_id::{node_of, person_of};
use crate::error::{Fault, whole};
use crate::ids::{MESSAGE, kind};
use crate::kinds::is_in;
use crate::ltp::{Props, Value};
use crate::names::ADDRESS;
use crate::ndb::u32_at;

/// The largest picture. Outlook makes them small; what servers take is smaller still.
const MOST_PICTURE: usize = 2 * 1024 * 1024;
/// The most members of a list.
const MOST_MEMBERS: usize = 10_000;
/// The year other programs write where nobody knows it.
const NO_YEAR: i16 = 1604;

/// What marks a member of a list ([MS-OXOCNTC] 2.2.2.2.4.1.1).
const WRAPPED: [u8; 16] = [
    0xc0, 0x91, 0xad, 0xd3, 0x51, 0x9d, 0xcf, 0x11, 0xa4, 0xa9, 0x00, 0xaa, 0x00, 0x47, 0xfa, 0xa4,
];

const FULL_NAME: Id = Id::Tag(0x3001);
const COMPANY: Id = Id::Tag(0x3a16);
const DEPARTMENT: Id = Id::Tag(0x3a18);
const TITLE: Id = Id::Tag(0x3a17);
const NICKNAME: Id = Id::Tag(0x3a4f);
const FILE_UNDER: Id = Id::Named(&ADDRESS, 0x8005);
const CHAT: Id = Id::Named(&ADDRESS, 0x8062);
const LIST_NAME: Id = Id::Named(&ADDRESS, 0x8053);
const MEMBERS: Id = Id::Named(&ADDRESS, 0x8055);
const ONE_OFFS: Id = Id::Named(&ADDRESS, 0x8054);
const MEMBER_STREAM: Id = Id::Named(&ADDRESS, 0x8064);
/// The day on the clock of whoever wrote it down, and the moment that day began there.
const BIRTHDAY: [Id; 2] = [Id::Named(&ADDRESS, 0x80de), Id::Tag(0x3a42)];
const ANNIVERSARY: [Id; 2] = [Id::Named(&ADDRESS, 0x80df), Id::Tag(0x3a41)];

/// Prefix, given, middle, family, suffix.
const NAME: [Id; 5] = [
    Id::Tag(0x3a45),
    Id::Tag(0x3a06),
    Id::Tag(0x3a44),
    Id::Tag(0x3a11),
    Id::Tag(0x3a05),
];

/// The first of the numbers of each of the three email addresses: what is shown, the kind, the address, what was shown at
/// first, and the entry id follow each other.
const EMAILS: [u32; 3] = [0x8080, 0x8090, 0x80a0];

fn phone_kinds() -> [(u16, Label); 19] {
    let named = |name: &str| Label::Custom(name.to_owned());
    [
        (0x3a1a, named("Primary")),
        (0x3a1c, Label::Mobile),
        (0x3a08, Label::Work),
        (0x3a1b, Label::Work),
        (0x3a57, Label::Main),
        (0x3a09, Label::Home),
        (0x3a2f, Label::Home),
        (0x3a1f, Label::Other),
        (0x3a1e, named("Car")),
        (0x3a1d, named("Radio")),
        (0x3a02, named("Callback")),
        (0x3a2e, named("Assistant")),
        (0x3a24, Label::WorkFax),
        (0x3a25, Label::HomeFax),
        (0x3a23, Label::OtherFax),
        (0x3a21, Label::Pager),
        (0x3a4b, named("TTY")),
        (0x3a2c, named("Telex")),
        (0x3a2d, named("ISDN")),
    ]
}

/// The parts of an address: box, street, city, region, code, country, and all of it as one text.
const ADDRESSES: [([Id; 7], Label); 3] = [
    (
        [
            Id::Named(&ADDRESS, 0x804a),
            Id::Named(&ADDRESS, 0x8045),
            Id::Named(&ADDRESS, 0x8046),
            Id::Named(&ADDRESS, 0x8047),
            Id::Named(&ADDRESS, 0x8048),
            Id::Named(&ADDRESS, 0x8049),
            Id::Named(&ADDRESS, 0x801b),
        ],
        Label::Work,
    ),
    (
        [
            Id::Tag(0x3a5e),
            Id::Tag(0x3a5d),
            Id::Tag(0x3a59),
            Id::Tag(0x3a5c),
            Id::Tag(0x3a5b),
            Id::Tag(0x3a5a),
            Id::Named(&ADDRESS, 0x801a),
        ],
        Label::Home,
    ),
    (
        [
            Id::Tag(0x3a64),
            Id::Tag(0x3a63),
            Id::Tag(0x3a5f),
            Id::Tag(0x3a62),
            Id::Tag(0x3a61),
            Id::Tag(0x3a60),
            Id::Named(&ADDRESS, 0x801c),
        ],
        Label::Other,
    ),
];
/// The address letters go to. It is a copy of one of those, but not in every file.
const MAILING: [Id; 7] = [
    Id::Tag(0x3a2b),
    Id::Tag(0x3a29),
    Id::Tag(0x3a27),
    Id::Tag(0x3a28),
    Id::Tag(0x3a2a),
    Id::Tag(0x3a26),
    Id::Tag(0x3a15),
];

fn pages() -> [(Id, Label); 4] {
    [
        (Id::Tag(0x3a51), Label::Work),
        (Id::Named(&ADDRESS, 0x802b), Label::Work),
        (Id::Tag(0x3a50), Label::Home),
        (Id::Tag(0x3a4c), Label::Custom("FTP".to_owned())),
    ]
}

/// What a contact can say and an address file cannot, or no address book reads there.
const FIELDS: [(Id, &str); 23] = [
    (Id::Tag(0x3a19), "Office"),
    (Id::Tag(0x3a46), "Profession"),
    (Id::Tag(0x3a4e), "Manager"),
    (Id::Tag(0x3a30), "Assistant"),
    (Id::Tag(0x3a48), "Spouse"),
    (Id::Tag(0x3a58), "Children"),
    (Id::Tag(0x3a43), "Hobbies"),
    (Id::Tag(0x3a0d), "Location"),
    (Id::Tag(0x3a0c), "Language"),
    (Id::Tag(0x3a47), "Referred by"),
    (Id::Tag(0x3a00), "Account"),
    (Id::Tag(0x3a4a), "Customer ID"),
    (Id::Tag(0x3a07), "Government ID"),
    (Id::Tag(0x3a10), "Organization ID"),
    (Id::Tag(0x3a49), "Computer"),
    (Id::Named(&ADDRESS, 0x802c), "Phonetic first name"),
    (Id::Named(&ADDRESS, 0x802d), "Phonetic last name"),
    (Id::Named(&ADDRESS, 0x802e), "Phonetic company"),
    (Id::Named(&ADDRESS, 0x80d8), "Free/busy address"),
    (Id::Named(&ADDRESS, 0x804f), "User field 1"),
    (Id::Named(&ADDRESS, 0x8050), "User field 2"),
    (Id::Named(&ADDRESS, 0x8051), "User field 3"),
    (Id::Named(&ADDRESS, 0x8052), "User field 4"),
];
const BILLING: Id = Id::Named(&crate::names::COMMON, 0x8535);
const GENDER: Id = Id::Tag(0x3a4d);
const CERTIFICATES: Id = Id::Tag(0x3a70);

/// Writes the contact, or the list of contacts, in `props`.
pub(super) fn write<R: Read + Seek>(
    reader: &mut Reader<'_, '_, R>,
    props: &Props,
) -> Result<String, Fault> {
    let mut card = Contact::new(&reader.known.uid(reader.nid), CardVersion::V3);
    if is_in(&reader.class, "IPM.DistList") {
        reader.list(props, &mut card)?;
    } else {
        reader.person_card(props, &mut card)?;
    }
    let (note, _) = reader.description(props)?;
    card.set_note(&note);
    let categories = reader.categories(props)?;
    if !categories.is_empty() {
        let names = categories.iter().map(String::as_str).collect::<Vec<_>>();
        card.set_categories(&names);
    }
    let modified = reader.time(props, Id::Tag(MODIFIED))?;
    if let Some(modified) = modified.and_then(moment) {
        card.touch(modified);
    }
    let mut lines = Vec::new();
    if matches!(reader.number(props, Id::Tag(SENSITIVITY))?, Some(1..=3)) {
        lines.push("CLASS:PRIVATE".to_owned());
    }
    for file in reader.attached(props)?.0 {
        let is_picture = file.is_picture || file.name.eq_ignore_ascii_case("ContactPicture.jpg");
        let line = (is_picture && lines.iter().all(|line| !line.starts_with("PHOTO")))
            .then(|| picture(&file))
            .flatten();
        match line {
            Some(line) => lines.push(line),
            None => reader.composer.lose_one(LossKind::File, Some(file.name)),
        }
    }
    // What is shown must not be empty, and `to_text` of a card sees to it.
    if card.full_name().is_empty() {
        let name = card.display_name();
        card.set_full_name(&name);
    }
    Ok(with_lines(card.component(), &lines))
}

/// The line that has a picture; `None` for one that is none, or too large.
fn picture(file: &Attached) -> Option<String> {
    use base64::Engine as _;
    let bytes = &file.bytes;
    let kind = [
        (&b"\xff\xd8\xff"[..], "JPEG"),
        (b"\x89PNG\r\n\x1a\n", "PNG"),
        (b"GIF8", "GIF"),
        (b"BM", "BMP"),
    ]
    .into_iter()
    .find_map(|(start, kind)| bytes.starts_with(start).then_some(kind))?;
    if bytes.len() > MOST_PICTURE {
        return None;
    }
    let mut line = format!("PHOTO;ENCODING=b;TYPE={kind}:");
    base64::engine::general_purpose::STANDARD.encode_string(bytes, &mut line);
    // Lines of at most 75 bytes, those after the first with a space before them (RFC 2425 5.8.1).
    let mut folded = String::with_capacity(line.len() + line.len() / 24);
    for (index, piece) in line.as_bytes().chunks(74).enumerate() {
        if index > 0 {
            folded.push_str("\r\n ");
        }
        // It is ASCII, so nothing is cut in two.
        folded.push_str(std::str::from_utf8(piece).unwrap_or_default());
    }
    Some(folded)
}

impl<R: Read + Seek> Reader<'_, '_, R> {
    /// Reads a text for each of `ids`, empty where there is none.
    fn all<const N: usize>(&mut self, props: &Props, ids: &[Id; N]) -> Result<[String; N], Fault> {
        let mut all = [const { String::new() }; N];
        for (text, id) in all.iter_mut().zip(ids) {
            *text = self.words(props, *id)?.unwrap_or_default();
        }
        Ok(all)
    }

    fn person_card(&mut self, props: &Props, card: &mut Contact) -> Result<(), Fault> {
        let [prefix, given, middle, family, suffix] = self.all(props, &NAME)?;
        card.set_name(&Name {
            given,
            middle,
            family,
            prefix,
            suffix,
        });
        let [company, department] = self.all(props, &[COMPANY, DEPARTMENT])?;
        card.set_company(&company, &department);
        card.set_title(&self.words(props, TITLE)?.unwrap_or_default());
        card.set_nickname(&self.words(props, NICKNAME)?.unwrap_or_default());
        let emails = self.emails(props)?;
        card.set_emails(&emails);
        let phones = self.phones(props)?;
        card.set_phones(&phones);
        let addresses = self.addresses(props)?;
        card.set_addresses(&addresses);
        if let Some(address) = self.words(props, CHAT)? {
            card.set_chats(&[Chat {
                address,
                ..Chat::default()
            }]);
        }
        let mut own = Vec::<Page>::new();
        for (id, label) in pages() {
            let address = self.words(props, id)?.unwrap_or_default();
            if !address.is_empty() && own.iter().all(|page| page.address != address) {
                own.push(Page { address, label });
            }
        }
        card.set_pages(&own);
        let birthday = self.day(props, BIRTHDAY)?;
        card.set_birthday(birthday.as_ref());
        let anniversary = self.day(props, ANNIVERSARY)?;
        card.set_anniversary(anniversary.as_ref());

        // The name as it was written down is worth more than its parts put together.
        let shown = match self.words(props, FULL_NAME)? {
            None => self.subject(props)?,
            shown => shown,
        };
        let shown = match shown {
            None if card.display_name().is_empty() => self.words(props, FILE_UNDER)?,
            shown => shown,
        };
        if let Some(shown) = shown {
            card.set_full_name(&shown);
        }
        self.lose_fields(props, &FIELDS)?;
        self.lose_fields(props, &[(BILLING, "Billing")])?;
        match self.number(props, GENDER)? {
            Some(1) => self.lose_field("Gender", "Female"),
            Some(2) => self.lose_field("Gender", "Male"),
            _ => {}
        }
        match self.value(props, CERTIFICATES)? {
            Some(Value::ManyBytes(all)) if !all.is_empty() => {
                self.lose_field("Certificates", &all.len().to_string());
            }
            _ => {}
        }
        Ok(())
    }

    fn emails(&mut self, props: &Props) -> Result<Vec<Email>, Fault> {
        let mut emails = Vec::<Email>::new();
        for first in EMAILS {
            let id = |more: u32| Id::Named(&ADDRESS, first + more);
            let [shown, address, original] = self.all(props, &[id(0), id(3), id(4)])?;
            let entry = self.bytes(props, id(5))?;
            let entry = entry.and_then(|entry| person_of(&entry, self.pages.text)?.1);
            if shown.is_empty() && address.is_empty() && original.is_empty() && entry.is_none() {
                continue;
            }
            // Of somebody in a company the address is a place in its directory, and beside it stands the real one.
            let some = |text: String| Some(text).filter(|text| !text.is_empty());
            let person = Person::new(some(shown), &[some(address), some(original), entry]);
            match person {
                Some(Person {
                    address: Some(address),
                    ..
                }) => {
                    let address = address.as_str().to_owned();
                    let key = address_key(&address);
                    let is_new = |known: &Email| address_key(&known.address) != key;
                    if emails.iter().all(is_new) {
                        emails.push(Email {
                            is_preferred: emails.is_empty(),
                            label: Label::Other,
                            address,
                        });
                    }
                }
                person => {
                    let name = person.map(|person| person.name);
                    self.composer.lose_one(LossKind::Address, name);
                }
            }
        }
        // One alone needs no mark.
        if let [only] = emails.as_mut_slice() {
            only.is_preferred = false;
        }
        Ok(emails)
    }

    fn phones(&mut self, props: &Props) -> Result<Vec<Phone>, Fault> {
        let mut phones = Vec::<Phone>::new();
        for (tag, label) in phone_kinds() {
            // The second ones can be several.
            let numbers = self.value(props, Id::Tag(tag))?;
            let numbers = numbers.map(|value| value.texts(self.pages.text));
            for number in numbers.unwrap_or_default() {
                let phone = Phone {
                    number: number.trim().to_owned(),
                    label: label.clone(),
                    is_preferred: tag == 0x3a1a,
                };
                if phones.iter().all(|known| *known != phone) {
                    phones.push(phone);
                }
            }
        }
        Ok(phones)
    }

    fn address(&mut self, props: &Props, ids: &[Id; 7]) -> Result<Option<PostalAddress>, Fault> {
        let [po_box, street, city, region, code, country, whole] = self.all(props, ids)?;
        let mut address = PostalAddress {
            po_box,
            street,
            city,
            region,
            code,
            country,
            ..PostalAddress::default()
        };
        if address == PostalAddress::default() {
            // It was never taken apart.
            address.street = whole;
        }
        Ok(Some(address).filter(|address| *address != PostalAddress::default()))
    }

    fn addresses(&mut self, props: &Props) -> Result<Vec<PostalAddress>, Fault> {
        let mut addresses = Vec::new();
        for (ids, label) in ADDRESSES {
            if let Some(address) = self.address(props, &ids)? {
                addresses.push(PostalAddress { label, ..address });
            }
        }
        if addresses.is_empty() {
            addresses.extend(self.address(props, &MAILING)?);
        }
        Ok(addresses)
    }

    fn day(&mut self, props: &Props, [local, moment]: [Id; 2]) -> Result<Option<CardDate>, Fault> {
        let day = if let Some(at) = self.time(props, local)? {
            Some(at.date())
        } else {
            let at = self.time(props, moment)?;
            if at.is_some_and(day_is_doubtful) {
                self.composer.lose(LossKind::Doubtful, None);
            }
            at.and_then(day_of)
        };
        Ok(day.and_then(|day| {
            let day = if day.year() == NO_YEAR {
                PartialDate::yearly(day.month(), day.day())?
            } else {
                PartialDate::full(day)
            };
            Some(CardDate::Day(day))
        }))
    }

    /// A list of contacts becomes a group.
    fn list(&mut self, props: &Props, card: &mut Contact) -> Result<(), Fault> {
        let name = match self.words(props, LIST_NAME)? {
            None => self.words(props, FULL_NAME)?,
            name => name,
        };
        let name = match name {
            None => self.subject(props)?,
            name => name,
        };
        card.make_group();
        card.set_full_name(&name.unwrap_or_default());

        let mut all = self.members(props)?;
        if all.len() > MOST_MEMBERS {
            self.composer.lose(LossKind::People, None);
            all.truncate(MOST_MEMBERS);
        }
        let mut members = Vec::new();
        for (id, one_off) in all {
            match self.member(&id, &one_off)? {
                Ok(member) if !members.contains(&member) => members.push(member),
                Ok(_) => {}
                Err(name) => self.composer.lose_one(LossKind::Address, name),
            }
        }
        card.set_members(&members);
        Ok(())
    }

    /// The members of a list: the id of each, and who it is without that.
    fn members(&mut self, props: &Props) -> Result<Vec<ListMember>, Fault> {
        // A long list stands in a stream of its own, and the others are then cut short.
        if let Some(stream) = self.bytes(props, MEMBER_STREAM)? {
            let (members, is_cut) = members_in(&stream);
            if is_cut {
                self.composer.lose(LossKind::People, None);
            }
            if !members.is_empty() {
                return Ok(members);
            }
        }
        let mut many = |id| {
            Ok::<_, Fault>(match self.value(props, id)? {
                Some(Value::ManyBytes(all)) => all,
                _ => Vec::new(),
            })
        };
        let (ids, one_offs) = (many(MEMBERS)?, many(ONE_OFFS)?);
        let mut one_offs = one_offs.into_iter();
        let ids = ids.into_iter();
        Ok(ids
            .map(|id| (id, one_offs.next().unwrap_or_default()))
            .collect())
    }

    /// One member; its name when nothing leads to it.
    fn member(
        &mut self,
        id: &[u8],
        one_off: &[u8],
    ) -> Result<Result<Member, Option<String>>, Fault> {
        let is_wrapped = id.get(4..20) == Some(&WRAPPED);
        let inside = if is_wrapped { id.get(21..) } else { None };
        // A contact or a list of this file, if it is still there.
        if let (Some(kind_of), Some(inside)) = (id.get(20).filter(|_| is_wrapped), inside)
            && matches!(kind_of & 0x0f, 3 | 4)
            && let Some(nid) = node_of(inside).filter(|nid| kind(*nid) == MESSAGE)
            && let Ok(Some(_)) = whole(self.composer.ndb.node(nid))?
        {
            return Ok(Ok(Member::Card(self.known.uid(nid))));
        }
        let page = self.pages.text;
        let mut name = None;
        for id in [one_off, inside.unwrap_or(id)] {
            let Some((own, address)) = person_of(id, page) else {
                continue;
            };
            let own = Some(own).filter(|own| !own.trim().is_empty());
            match Person::new(own.clone(), &[address, None, None]) {
                Some(Person {
                    address: Some(address),
                    ..
                }) => return Ok(Ok(Member::Mailbox(address.as_str().to_owned()))),
                person => name = name.or(person.map(|person| person.name)),
            }
        }
        Ok(Err(name))
    }
}

/// The id of a member of a list, and who it is without that.
type ListMember = (Vec<u8>, Vec<u8>);

/// The members in `PidLidDistributionListStream`, and whether some are missing.
fn members_in(stream: &[u8]) -> (Vec<ListMember>, bool) {
    // A version, a build and flags stand before their number, and three sizes after it.
    let Some(count) = u32_at(stream, 12) else {
        return (Vec::new(), true);
    };
    let mut rest = Bytes(stream.get(28..).unwrap_or_default());
    let mut members = Vec::new();
    for _ in 0..count {
        let mut next = || {
            let member = (rest.sized()?.to_vec(), rest.sized()?.to_vec());
            rest.sized()?;
            Some(member)
        };
        match next() {
            Some(member) if members.len() <= MOST_MEMBERS => members.push(member),
            _ => return (members, true),
        }
    }
    (members, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_in_a_stream() {
        let mut stream = [1_u32, 7, 0, 2, 5, 1, 0].map(u32::to_le_bytes).concat();
        for bytes in [&b"abc"[..], b"d", b"", b"ef", b"", b""] {
            stream.extend(u32::try_from(bytes.len()).unwrap().to_le_bytes());
            stream.extend(bytes);
        }
        let expected = vec![
            (b"abc".to_vec(), b"d".to_vec()),
            (b"ef".to_vec(), Vec::new()),
        ];
        assert_eq!(members_in(&stream), (expected.clone(), false));
        assert_eq!(
            members_in(&stream[..stream.len() - 1]),
            (expected[..1].to_vec(), true)
        );
        assert_eq!(members_in(&stream[..15]), (Vec::new(), true));
        stream[12..16].fill(0xff);
        assert_eq!(members_in(&stream), (expected, true));
    }

    #[test]
    fn pictures_by_what_they_are() {
        let file = |bytes: &[u8]| Attached {
            name: String::new(),
            media_type: String::new(),
            is_picture: true,
            bytes: bytes.to_vec(),
        };
        assert_eq!(
            picture(&file(b"GIF89a")).as_deref(),
            Some("PHOTO;ENCODING=b;TYPE=GIF:R0lGODlh")
        );
        assert_eq!(picture(&file(b"<svg/>")), None);
        let mut large = b"\xff\xd8\xff".to_vec();
        large.resize(MOST_PICTURE, 7);
        let line = picture(&file(&large)).unwrap();
        assert!(line.split("\r\n").all(|line| line.len() <= 75));
        large.push(7);
        assert_eq!(picture(&file(&large)), None);
    }
}
