//! A whole address book as cards (RFC 2426), for a file of the user's own.
//!
//! What a `CardDAV` server has are cards already and are given as they are, groups with them. Google's and Microsoft's contacts are written
//! here in version 3, which every program reads, with what my-mail has no place for as Apple's and Google's programs write it. **What a
//! card has no word for is named** ([`ContactLoss`]): nothing is left out in silence.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_google::ContactRecord as Person;
use my_mail_graph::{ContactCard as OutlookCard, ContactRecord as Outlook};
use my_mail_ical::{CardVersion, Contact};
use my_mail_model::{
    ContactMore, ContactNews, ContactRecord, ContactWish, GroupKey, RemoteId, StoredContact,
};

use super::error::{ContactError, ContactRefusal};
use super::{Contacts, Cursor, aside, dav, google, graph};
use crate::copies::{EveryFile, made_uid};

/// So often a reading begins again when the server knows no more where it was.
const LOOKS: usize = 3;

/// Something of a contact, or of an address book, that is not in its file.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum ContactLoss {
    /// The pictures: neither Google nor Microsoft gives them with the contacts. Of an address book, not of a contact.
    Pictures,
    /// A group nobody is in, by its name: a card says only which groups somebody is in. Of an address book.
    EmptyGroup(String),
    /// A field the user made up, by its name.
    OwnField(String),
    /// Something else, by the name the server has for it. Of an address book when Google never says whether a contact has it (`fileAses`).
    Detail(String),
}

impl std::fmt::Debug for ContactLoss {
    /// Without the user's words.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pictures => formatter.write_str("Pictures"),
            Self::EmptyGroup(_) => formatter.write_str("EmptyGroup"),
            Self::OwnField(_) => formatter.write_str("OwnField"),
            Self::Detail(name) => write!(formatter, "Detail({name})"),
        }
    }
}

/// A contact, or a group that is a card, as it stands in a file.
#[derive(Debug, Clone)]
pub struct SavedContact {
    /// The card.
    pub card: Contact,
    /// What it is shown as, to name what was lost.
    pub name: String,
    /// What is not in it.
    pub losses: Vec<ContactLoss>,
}

/// Some contacts of an address book.
#[derive(Debug, Default)]
pub struct SavedContacts {
    /// Those that can be read.
    pub contacts: Vec<SavedContact>,
    /// So many more are there and cannot be.
    pub unreadable: usize,
    /// What is not in the file of the address book as a whole.
    pub losses: Vec<ContactLoss>,
}

/// An address book that is being read from its beginning to its end.
#[derive(Debug)]
pub struct ContactReading<M, G> {
    client: Contacts<M, G>,
    place: RemoteId,
    files: EveryFile,
    is_over: bool,
}

/// What Google or Microsoft has, by the rounds that brought it.
#[derive(Default)]
struct Found {
    contacts: BTreeMap<String, StoredContact>,
    groups: BTreeMap<String, String>,
    unreadable: BTreeSet<String>,
    unnamed: usize,
}

impl Found {
    fn take(&mut self, news: Vec<ContactNews>) {
        for one in news {
            match one {
                ContactNews::Contact(stored) => {
                    let id = stored.contact.id.as_str().to_owned();
                    self.unreadable.remove(&id);
                    self.contacts.insert(id, *stored);
                }
                ContactNews::AllGroups(groups) => {
                    let named = groups.into_iter();
                    self.groups = named
                        .map(|group| (group.id.as_str().to_owned(), group.name))
                        .collect();
                }
                ContactNews::Group(group) => {
                    self.groups
                        .insert(group.id.as_str().to_owned(), group.name.clone());
                }
                ContactNews::Removed(id) => {
                    self.contacts.remove(id.as_str());
                    self.groups.remove(id.as_str());
                    self.unreadable.remove(id.as_str());
                }
                ContactNews::Renamed { from, .. } => {
                    self.contacts.remove(from.as_str());
                }
                ContactNews::Unreadable(id) => {
                    self.unreadable.insert(id.as_str().to_owned());
                }
                // Said only of a change, and this is a reading from the start.
                ContactNews::Members { .. } | ContactNews::Favourite { .. } => {}
            }
        }
    }
}

/// Text as a value of a card has it (RFC 2426 4).
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        match letter {
            '\\' | ',' | ';' => out.extend(['\\', letter]),
            '\n' => out.push_str("\\n"),
            letter if letter.is_control() => {}
            letter => out.push(letter),
        }
    }
    out
}

/// Properties a card gets beside those my-mail shows, as lines of a file.
#[derive(Default)]
struct More {
    lines: String,
    labels: usize,
    losses: BTreeSet<ContactLoss>,
}

impl More {
    fn say(&mut self, name: &str, text: &str) {
        if !text.trim().is_empty() {
            self.lines.push_str(name);
            self.lines.push(':');
            self.lines.push_str(&escaped(text));
            self.lines.push_str("\r\n");
        }
    }

    /// With a label of its own, as Apple's and Google's programs write it.
    fn labelled(&mut self, name: &str, value: &str, label: &str) {
        if value.trim().is_empty() {
            return;
        }
        self.labels += 1;
        // Numbers of our own: those of the card begin with "item".
        let group = format!("more{}", self.labels);
        self.say(&format!("{group}.{name}"), value);
        self.say(&format!("{group}.X-ABLabel"), label);
    }

    fn related(&mut self, name: &str, kind: &str) {
        // Their words for these stand in marks, so that each program shows its own.
        let label = match kind.trim().to_ascii_lowercase().as_str() {
            "spouse" => "_$!<Spouse>!$_".to_owned(),
            "child" => "_$!<Child>!$_".to_owned(),
            "mother" => "_$!<Mother>!$_".to_owned(),
            "father" => "_$!<Father>!$_".to_owned(),
            "parent" => "_$!<Parent>!$_".to_owned(),
            "brother" => "_$!<Brother>!$_".to_owned(),
            "sister" => "_$!<Sister>!$_".to_owned(),
            "friend" => "_$!<Friend>!$_".to_owned(),
            "manager" => "_$!<Manager>!$_".to_owned(),
            "assistant" => "_$!<Assistant>!$_".to_owned(),
            "partner" | "domesticpartner" => "_$!<Partner>!$_".to_owned(),
            _ => kind.trim().to_owned(),
        };
        self.labelled("X-ABRELATEDNAMES", name, &label);
    }

    fn lose(&mut self, name: &str) {
        self.losses.insert(ContactLoss::Detail(name.to_owned()));
    }

    /// What is said a second time, where the card has said it once already.
    fn again(&mut self, more: &[ContactMore]) {
        use my_mail_model::ContactField as Ours;
        for one in more {
            match one.field {
                Ours::Nickname => self.say("NICKNAME", &one.text),
                Ours::Company => self.say("ORG", &one.text),
                Ours::JobTitle => self.say("TITLE", &one.text),
                Ours::Notes => self.say("NOTE", &one.text),
                field => self.lose(&format!("{field:?}")),
            }
        }
    }

    /// What only Google has.
    fn of_google(&mut self, person: &Person) {
        let card = &person.card;
        self.say("X-PHONETIC-FIRST-NAME", &card.spoken_given_name);
        self.say("X-PHONETIC-LAST-NAME", &card.spoken_surname);
        for one in &card.related {
            self.related(&one.name, &one.kind);
        }
        for one in &card.occasions {
            // A day of no month and year is none that a program would show.
            let Some((month, day)) = one.date.month_day() else {
                self.lose("events");
                continue;
            };
            let date = match one.date.year() {
                Some(year) => format!("{year:04}-{month:02}-{day:02}"),
                None => format!("--{month:02}-{day:02}"),
            };
            let label = if one.kind.eq_ignore_ascii_case("anniversary") {
                "_$!<Anniversary>!$_"
            } else {
                one.kind.trim()
            };
            self.labelled("X-ABDATE", &date, label);
        }
        for one in &card.custom {
            self.losses.insert(ContactLoss::OwnField(one.name.clone()));
        }
        for name in person.not_shown() {
            self.lose(name);
        }
    }

    /// What only Microsoft has.
    fn of_microsoft(&mut self, card: &OutlookCard) {
        self.say("X-PHONETIC-FIRST-NAME", &card.spoken_given_name);
        self.say("X-PHONETIC-LAST-NAME", &card.spoken_surname);
        self.say("X-PHONETIC-ORG", &card.spoken_company);
        self.say("SORT-STRING", &card.file_as);
        self.say("ROLE", &card.profession);
        self.related(&card.spouse, "spouse");
        self.related(&card.manager, "manager");
        self.related(&card.assistant, "assistant");
        for child in &card.children {
            self.related(child, "child");
        }
        for (said, name) in [
            (&card.office, "officeLocation"),
            (&card.initials, "initials"),
        ] {
            if !said.trim().is_empty() {
                self.lose(name);
            }
        }
    }
}

/// The card of one of Google's or Microsoft's contacts.
fn written(
    said: &ContactRecord,
    groups: &BTreeMap<String, String>,
    mut more: More,
) -> Result<SavedContact, ContactRefusal> {
    let mut contact = Contact::new(&made_uid(&said.id), CardVersion::V3);
    let mut wish = ContactWish::all_of(&said.card);
    if dav::say(&mut contact, &wish).is_err() {
        wish.birthday = None;
        more.lose("birthday");
        contact = Contact::new(&made_uid(&said.id), CardVersion::V3);
        dav::say(&mut contact, &wish)?;
    }
    if !said.shown_name.trim().is_empty() {
        contact.set_full_name(said.shown_name.trim());
    }
    let names: BTreeSet<&str> = said
        .groups
        .iter()
        .filter_map(|group| match group {
            GroupKey::Name(name) => Some(name.as_str()),
            GroupKey::Item(id) => groups.get(id.as_str()).map(String::as_str),
        })
        .collect();
    let names: Vec<&str> = names.into_iter().collect();
    contact.set_categories(&names);
    more.again(&said.more);
    if said.is_favourite {
        more.lose("starred");
    }
    for field in &said.in_part {
        more.lose(&format!("{field:?}"));
    }
    if !more.lines.is_empty() {
        const END: &str = "END:VCARD\r\n";
        let text = contact.to_text();
        let text = text.strip_suffix(END).unwrap_or(&text);
        let text = format!("{text}{}{END}", more.lines);
        let read = Contact::read_all(text.as_bytes()).ok();
        let read = read.and_then(|mut all| if all.len() == 1 { all.pop() } else { None });
        contact = read.ok_or(ContactRefusal::Invalid("a card that cannot be read again"))?;
    }
    Ok(SavedContact {
        name: said.shown_name.clone(),
        card: contact,
        losses: more.losses.into_iter().collect(),
    })
}

/// A contact with what its server alone has.
fn save(
    stored: &StoredContact,
    groups: &BTreeMap<String, String>,
    is_google: bool,
) -> Result<SavedContact, ContactRefusal> {
    let mut more = More::default();
    let id = &stored.contact.id;
    if is_google {
        more.of_google(&google::read_kept(&stored.kept, id)?);
    } else {
        let record: Outlook = graph::read_kept(&stored.kept, id)?;
        more.of_microsoft(&record.card);
    }
    written(&stored.contact, groups, more)
}

fn save_all(found: &Found, is_google: bool) -> SavedContacts {
    let mut saved = SavedContacts {
        unreadable: found.unnamed + found.unreadable.len(),
        ..SavedContacts::default()
    };
    let mut used = BTreeSet::new();
    for stored in found.contacts.values() {
        used.extend(
            stored
                .contact
                .groups
                .iter()
                .filter_map(|group| match group {
                    GroupKey::Item(id) => Some(id.as_str()),
                    GroupKey::Name(_) => None,
                }),
        );
        match save(stored, &found.groups, is_google) {
            Ok(one) => saved.contacts.push(one),
            Err(error) => {
                tracing::debug!(%error, "a contact could not be written as a card");
                saved.unreadable += 1;
            }
        }
    }
    let empty = found
        .groups
        .iter()
        .filter(|(id, _)| !used.contains(id.as_str()));
    saved.losses = empty
        .map(|(_, name)| ContactLoss::EmptyGroup(name.clone()))
        .collect();
    if !saved.contacts.is_empty() {
        saved.losses.push(ContactLoss::Pictures);
        if is_google {
            // The name a contact is filed under, which Google gives to nobody.
            saved
                .losses
                .push(ContactLoss::Detail("fileAses".to_owned()));
        }
    }
    saved
}

impl<M, G> Contacts<M, G> {
    /// Reads everybody in an address book.
    #[must_use]
    pub fn read_whole(&self, place: &RemoteId) -> ContactReading<M, G> {
        ContactReading {
            client: self.clone(),
            place: place.clone(),
            files: EveryFile::default(),
            is_over: false,
        }
    }
}

impl<M, G> ContactReading<M, G>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    /// The next contacts, in no order; `None` when there are no more. Everybody comes once.
    ///
    /// # Errors
    ///
    /// Any [`ContactError`]. Nothing is lost with it: the same ones come when it is asked again.
    /// [`ErrorKind::NotFound`](crate::ErrorKind::NotFound): the address book is gone.
    pub async fn next(&mut self) -> Result<Option<SavedContacts>, ContactError> {
        let is_google = match &self.client {
            Contacts::Dav(client) => {
                let server = &client.server;
                let at = server.collection(&self.place, self.files.is_new()).await?;
                let found = self.files.next::<Contact>(&server.client, &at).await?;
                return Ok(found.map(|(items, unreadable)| SavedContacts {
                    contacts: items.into_iter().map(of_file).collect(),
                    unreadable,
                    losses: Vec::new(),
                }));
            }
            Contacts::Google(_) => true,
            Contacts::Microsoft(_) => false,
        };
        if self.is_over {
            return Ok(None);
        }
        let mut found = self.everybody().await?;
        let in_part = found.contacts.values();
        let in_part = in_part.filter(|one| !one.contact.in_part.is_empty());
        let in_part: Vec<RemoteId> = in_part.map(|one| one.contact.id.clone()).collect();
        for id in in_part {
            let whole = self.client.contact(&self.place, &id).await?;
            found.take(vec![whole]);
        }
        let saved = aside(move || save_all(&found, is_google)).await?;
        self.is_over = true;
        Ok(Some(saved))
    }

    async fn everybody(&self) -> Result<Found, ContactError> {
        let mut found = Found::default();
        let mut cursor: Option<Cursor> = None;
        let mut begun = 0;
        loop {
            let round = self.client.round(&self.place, cursor.as_ref()).await?;
            if round.begins {
                begun += 1;
                if begun > LOOKS {
                    return Err(ContactRefusal::Invalid("a list that never ends").into());
                }
                found = Found::default();
            }
            found.take(round.news);
            found.unnamed += round.unnamed;
            if !round.has_more {
                return Ok(found);
            }
            cursor = Some(round.cursor);
        }
    }
}

fn of_file(item: my_mail_dav::Item<Contact>) -> SavedContact {
    let mut losses = Vec::new();
    if !item.is_whole() {
        // Lines that are none, or an end that never came.
        losses.push(ContactLoss::Detail("VCARD".to_owned()));
    }
    SavedContact {
        name: item.file.display_name(),
        card: item.file,
        losses,
    }
}
