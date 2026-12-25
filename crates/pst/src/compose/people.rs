//! Who a message is from and to ([MS-OXOMSG] 2.2.1, [MS-OXCMSG] 2.2.1). The people it goes to are a table that
//! every message has to have ([MS-PST] 2.4.5.3); drafts of other programs do not always.
//!
//! Inside a company Outlook names people by their place in the directory, which nobody else can use. Their internet
//! address stands in other properties, not in all files. Where it is nowhere, the name alone is given: no address is
//! made up.

use std::io::{Read, Seek};

use my_mail_compose::Recipient;
use my_mail_mime::{Outgoing, Seed, SentTime};
use my_mail_model::{EmailAddress, Timestamp, address_key};

use super::Composer;
use crate::LossKind;
use crate::entry_id::{list, person_of};
use crate::error::{Damage, Fault, whole};
use crate::ids::RECIPIENTS;
use crate::ltp::{Props, Table, Value};
use crate::ndb::u32_at;

/// The most people of one message.
const MAX_PEOPLE: usize = 10_000;

/// Somebody.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Person {
    pub(super) name: String,
    pub(super) address: Option<EmailAddress>,
    /// What a report says about the delivery to them.
    pub(super) note: Option<String>,
}

/// Everybody a message names.
#[derive(Default)]
pub(super) struct People {
    pub(super) from: Option<Person>,
    /// Who really sent it, when that is somebody else.
    pub(super) sender: Option<Person>,
    pub(super) reply_to: Vec<Person>,
    pub(super) to: Vec<Person>,
    pub(super) cc: Vec<Person>,
    pub(super) bcc: Vec<Person>,
}

/// The properties one person is in: name, address, internet address, entry id.
pub(super) type Names = [u16; 4];

pub(super) const FROM: Names = [0x0042, 0x0065, 0x5d02, 0x0041];
pub(super) const SENDER: Names = [0x0c1a, 0x0c1f, 0x5d01, 0x0c19];
/// The columns of a recipient.
const RECIPIENT: Names = [0x3001, 0x3003, 0x39fe, 0x0fff];
const OTHER_NAME: u16 = 0x5ff6;
const NOTE: u16 = 0x0c1b;
const REPORT: u16 = 0x1001;
const KIND: u16 = 0x0c15;
const ABOUT: u16 = 0x5ffd;
const ANSWER: u16 = 0x5fff;
const REPLY_TO: u16 = 0x004f;
/// What Outlook shows of the people it goes to: `PidTagDisplayTo`, `PidTagDisplayCc`, `PidTagDisplayBcc`.
const SHOWN: [u16; 3] = [0x0e04, 0x0e03, 0x0e02];

/// Reads an address, however it is wrapped; `None` when it is none, or none that can be written.
pub(super) fn address(text: &str) -> Option<EmailAddress> {
    let text = text.trim();
    let text = text
        .split_at_checked(5)
        .filter(|(start, _)| start.eq_ignore_ascii_case("smtp:"))
        .map_or(text, |(_, rest)| rest);
    let text =
        text.trim_matches(|c: char| matches!(c, '<' | '>' | '\'' | '"') || c.is_whitespace());
    let address = text.parse::<EmailAddress>().ok()?;
    // The writer refuses a domain that cannot exist, and with it the whole message.
    let probe = Outgoing::new(
        Recipient::from(address.clone()),
        SentTime::new(Timestamp::from_unix_millis(0), 0),
        Seed::from_bytes([0; 32]),
    );
    probe.message_id().is_ok().then_some(address)
}

impl Person {
    /// Somebody by their name and the first of `addresses` that is one. `None` when nothing is known.
    pub(super) fn new(name: Option<String>, addresses: &[Option<String>; 3]) -> Option<Self> {
        let written = addresses.iter().flatten().next().cloned();
        let address = addresses
            .iter()
            .flatten()
            .find_map(|text| address(text))
            // Some programs put it where the name belongs.
            .or_else(|| address(name.as_deref()?));
        let name = name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        if name.is_none() && address.is_none() && written.is_none() {
            return None;
        }
        // Of a place in a directory the last part is a name.
        let last = |place: String| {
            let end = place.rsplit(['/', '=']).next().unwrap_or_default();
            end.trim().to_owned()
        };
        Some(Self {
            name: match (name, &address) {
                (Some(name), _) => name,
                (None, Some(_)) => String::new(),
                (None, None) => written.map(last).unwrap_or_default(),
            },
            address,
            note: None,
        })
    }
}

/// Somebody in the list of recipients.
pub(super) struct Invited {
    /// 1: they are needed; 2: they need not come; 3: a room or a thing. Of mail: to, copy, hidden copy.
    pub(super) kind: i64,
    /// `PidTagRecipientFlags`.
    pub(super) flags: i64,
    /// `PidTagRecipientTrackStatus`.
    pub(super) answer: i64,
    pub(super) person: Person,
}

impl People {
    /// All of them but those answers go to.
    pub(super) fn everybody(&self) -> impl Iterator<Item = &Person> {
        self.from
            .iter()
            .chain(&self.sender)
            .chain(&self.to)
            .chain(&self.cc)
            .chain(&self.bcc)
    }
}

impl Person {
    /// Somebody nobody knows: a message has to be from someone.
    pub(super) fn unknown() -> Self {
        Self {
            name: "Unknown sender".to_owned(),
            address: None,
            note: None,
        }
    }
}

impl<R: Read + Seek> Composer<'_, R> {
    /// Reads everybody a message names.
    pub(super) fn people(&mut self, props: &Props, page: Option<u32>) -> Result<People, Fault> {
        let from = self.person(props, FROM, page)?;
        let sender = self.person(props, SENDER, page)?;
        let mut people = People {
            reply_to: self.reply_to(props, page)?,
            ..People::default()
        };
        match (from, sender) {
            (Some(from), Some(sender)) => {
                let is_other = match (&from.address, &sender.address) {
                    (Some(from), Some(sender)) => {
                        address_key(from.as_str()) != address_key(sender.as_str())
                    }
                    _ => from.name != sender.name,
                };
                // The same person, once with an address and once without.
                let is_better = from.address.is_none() && from.name == sender.name;
                people.from = Some(if is_better { sender.clone() } else { from });
                people.sender = is_other.then_some(sender);
            }
            (from, sender) => people.from = from.or(sender),
        }
        // Answers go to whom it is from without being told.
        if let ([only], Some(from)) = (people.reply_to.as_slice(), &people.from)
            && only.address == from.address
            && (only.address.is_some() || only.name == from.name)
        {
            people.reply_to.clear();
        }
        self.recipients(props, page, &mut people)?;
        Ok(people)
    }

    pub(super) fn person(
        &mut self,
        props: &Props,
        [name, email, smtp, id]: Names,
        page: Option<u32>,
    ) -> Result<Option<Person>, Fault> {
        let addresses = [
            self.text(props, smtp, page)?,
            self.text(props, email, page)?,
            self.id_address(props, id, page)?,
        ];
        Ok(Person::new(self.text(props, name, page)?, &addresses))
    }

    fn reply_to(&mut self, props: &Props, page: Option<u32>) -> Result<Vec<Person>, Fault> {
        let value = self.get(props, REPLY_TO, LossKind::Details)?;
        let bytes = value.and_then(Value::bytes).unwrap_or_default();
        let ids = list(&bytes);
        let mut people = Vec::new();
        for id in ids.iter().take(MAX_PEOPLE) {
            let person = person_of(id, page).and_then(|(name, address)| {
                // Somebody in a directory has their place where others have a name.
                let is_place = name.starts_with("/o=") || name.starts_with("/O=");
                let (name, place) = if is_place {
                    (None, Some(name))
                } else {
                    (Some(name), None)
                };
                Person::new(name, &[address, place, None])
            });
            match person {
                Some(person) => people.push(person),
                None => self.lose(LossKind::Address, None),
            }
        }
        // The list says how many there are.
        let count = u32_at(&bytes, 0).unwrap_or_default() as usize;
        if ids.len() > MAX_PEOPLE || ids.len() < count {
            self.lose(LossKind::Address, None);
        }
        Ok(people)
    }

    fn recipients(
        &mut self,
        props: &Props,
        page: Option<u32>,
        people: &mut People,
    ) -> Result<(), Fault> {
        for one in self.everybody_invited(props, page)? {
            match one.kind {
                2 => people.cc.push(one.person),
                3 => people.bcc.push(one.person),
                _ => people.to.push(one.person),
            }
        }
        Ok(())
    }

    /// Everybody a message goes to, or an appointment is with, in the order of the file.
    pub(super) fn everybody_invited(
        &mut self,
        props: &Props,
        page: Option<u32>,
    ) -> Result<Vec<Invited>, Fault> {
        let mut all = Vec::new();
        let mut first = 0;
        let mut count = 0;
        let table = match whole(self.ndb.sub_node(props.sub, RECIPIENTS))? {
            Ok(None) => {
                for id in SHOWN {
                    if self.text(props, id, page)?.is_some() {
                        self.lose(LossKind::People, None);
                        break;
                    }
                }
                return Ok(all);
            }
            Ok(Some(node)) => whole(Table::open(self.ndb, node))?,
            Err(damage) => Err(damage),
        };
        let Ok(table) = table else {
            self.lose(LossKind::People, None);
            return Ok(all);
        };
        loop {
            let Ok(rows) = whole(table.row_ids(self.ndb, first))? else {
                self.lose(LossKind::People, None);
                return Ok(all);
            };
            let Some((last, _)) = rows.last() else {
                return Ok(all);
            };
            first = u64::from(*last) + 1;
            for (_, row) in rows {
                count += 1;
                if count > MAX_PEOPLE {
                    self.lose(LossKind::People, None);
                    return Ok(all);
                }
                match whole(self.recipient(&table, row, page))? {
                    Ok(Some(one)) => all.push(one),
                    Ok(None) | Err(_) => self.lose(LossKind::People, None),
                }
            }
        }
    }

    /// One recipient, and in which field they stand.
    fn recipient(
        &mut self,
        table: &Table,
        row: u32,
        page: Option<u32>,
    ) -> Result<Option<Invited>, Fault> {
        let row = table.row(self.ndb, row)?;
        let mut damage = None::<Damage>;
        let mut cell = |id: u16| {
            let value = whole(table.cell(self.ndb, &row, id))?;
            Ok::<_, Fault>(value.unwrap_or_else(|found| {
                damage = Some(found);
                None
            }))
        };
        let mut number = |id: u16| Ok::<_, Fault>(cell(id)?.and_then(|value| value.number()));
        let kind = number(KIND)?.unwrap_or(1);
        let flags = number(ABOUT)?.unwrap_or_default();
        let answer = number(ANSWER)?.unwrap_or_default();
        let mut text = |id: u16| {
            let text = cell(id)?.and_then(|text| text.text(page));
            Ok::<_, Fault>(text.filter(|text| !text.trim().is_empty()))
        };
        let [name, email, smtp, id] = RECIPIENT;
        let name = text(name)?.or(text(OTHER_NAME)?);
        let (smtp, email) = (text(smtp)?, text(email)?);
        let note = text(NOTE)?.or(text(REPORT)?);
        let id = cell(id)?.and_then(Value::bytes);
        let inside = id.and_then(|id| person_of(&id, page));
        let (own_name, own_address) = inside.unzip();
        let person = Person::new(name.or(own_name), &[smtp, email, own_address.flatten()]);
        if let (None, Some(damage)) = (&person, damage) {
            return Err(damage.into());
        }
        Ok(person.map(|person| Invited {
            // The upper bits say other things about them.
            kind: kind & 3,
            flags,
            answer,
            person: Person { note, ..person },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_however_they_are_wrapped() {
        for text in [
            "mara@example.com",
            " <mara@example.com> ",
            "'mara@example.com'",
            "SMTP:mara@example.com",
        ] {
            assert_eq!(address(text).unwrap().as_str(), "mara@example.com");
        }
        for text in ["", "smtp:", "/o=Example/cn=Recipients/cn=mara", "mara", "é"] {
            assert_eq!(address(text), None);
        }
    }

    #[test]
    fn a_person_by_what_is_known() {
        let person = |name: &str, addresses: [&str; 3]| {
            let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
            Person::new(some(name), &addresses.map(some)).map(|person| {
                let address = person.address.map(|address| address.as_str().to_owned());
                (person.name, address)
            })
        };
        let mara = Some("mara@example.com".to_owned());
        let place = "/o=Example/ou=First/cn=Recipients/cn=mara";
        assert_eq!(person("", ["", "", ""]), None);
        assert_eq!(
            person("Mara", ["", place, "mara@example.com"]),
            Some(("Mara".to_owned(), mara.clone()))
        );
        assert_eq!(
            person("Mara", ["", place, ""]),
            Some(("Mara".to_owned(), None))
        );
        assert_eq!(person("", ["", place, ""]), Some(("mara".to_owned(), None)));
        assert_eq!(
            person("mara@example.com", ["", "", ""]),
            Some(("mara@example.com".to_owned(), mara.clone()))
        );
        assert_eq!(
            person("", ["mara@example.com", "", ""]),
            Some((String::new(), mara))
        );
    }
}
