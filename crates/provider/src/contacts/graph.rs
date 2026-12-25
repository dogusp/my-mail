//! Microsoft's contacts: folders of them, groups that are names on each contact, and a fixed number of places for addresses and
//! numbers.
//!
//! - An email address has no kind. A phone is one at work, at home or the mobile one, a postal address one of three, and there
//!   is one web page. Anything else is refused, as it would be lost.
//! - The main folder has no id as long as nobody is in it, so it has a name of ours.
//! - Graph deletes whatever is there; what somebody else changed is looked for before.

use my_mail_graph::{
    AccessTokens, CalendarDate, ContactCard as Card, ContactChange, ContactField as Field,
    ContactFolderId, ContactId, ContactLimits, ContactOutcome as Outcome, ContactPlace,
    ContactRecord as Record, DeltaLink, GraphClient, Mailbox, PostalAddress, TransactionId,
};
use my_mail_model::{
    AccountKind, Birthday, ContactAbilities, ContactCall, ContactCard, ContactChat, ContactDay,
    ContactEmail, ContactField, ContactGroups, ContactLabel, ContactNews, ContactOutcome,
    ContactPage, ContactPhone, ContactPlaceRecord, ContactPostal, ContactRecord, ContactRights,
    ContactSaved, ContactWish, ContactWork, DirectoryAnswer, EmailAddress, GroupKey, Kept, Member,
    NewItemKey, PersonName, RemoteId, Seen, StoredContact, address_key,
};
use serde::{Deserialize, Serialize};

use super::error::{ContactError, ContactRefusal};
use super::{
    Attempt, ContactRound, Cursor, LOOKS, PlaceList, aside, check_change, done, in_the_way,
    is_as_wished, is_called, remote_id, words,
};
use crate::error::ErrorKind;

/// The main folder, by a name of ours.
const MAIN: &str = "main";
/// The most people shown for one search.
const MOST_FOUND: u16 = 50;
const LIMITS: ContactLimits = ContactLimits::MICROSOFT;

/// What they can do.
pub(super) const fn abilities(account: AccountKind) -> ContactAbilities {
    ContactAbilities {
        groups: ContactGroups::Names,
        favourites: false,
        directory: matches!(account, AccountKind::WorkOrSchool),
        kinds_of_email: false,
        birthday_without_year: false,
        limits: Some(my_mail_model::ContactLimits {
            emails: LIMITS.emails,
            chats: LIMITS.chat_addresses,
            work_phones: LIMITS.business_phones,
            home_phones: LIMITS.home_phones,
            mobile_phones: 1,
            addresses: 1,
            pages: 1,
        }),
    }
}

/// The contacts of a Microsoft account.
#[derive(Debug)]
pub struct Microsoft<M> {
    client: GraphClient<M>,
    account: AccountKind,
}

impl<M> Clone for Microsoft<M> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            account: self.account,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mark {
    Microsoft {
        folder: String,
        link: String,
    },
    /// Nobody was in the main folder.
    MicrosoftEmpty,
}

fn place(id: &RemoteId) -> Result<ContactPlace, ContactRefusal> {
    if id.as_str() == MAIN {
        return Ok(ContactPlace::Main);
    }
    ContactFolderId::from_stored(id.as_str())
        .map(ContactPlace::Folder)
        .ok_or(ContactRefusal::Invalid("no folder of Microsoft's"))
}

fn contact_id(id: &RemoteId) -> Result<ContactId, ContactRefusal> {
    ContactId::from_stored(id.as_str()).ok_or(ContactRefusal::Invalid("no contact of Microsoft's"))
}

fn group_name(group: &GroupKey) -> Result<String, ContactRefusal> {
    match group {
        GroupKey::Name(name) => Ok(words::line(name)),
        GroupKey::Item(_) => Err(ContactRefusal::NoSuchThing("groups with an id")),
    }
}

/// Outlook does not tell "Board" from "board".
fn is_same_group(one: &str, other: &str) -> bool {
    is_called(&one.to_lowercase(), &other.to_lowercase())
}

const fn field_of(field: Field) -> Option<ContactField> {
    use ContactField as Ours;
    Some(match field {
        Field::DisplayName
        | Field::GivenName
        | Field::MiddleName
        | Field::Surname
        | Field::Title
        | Field::Suffix => Ours::Name,
        Field::NickName => Ours::Nickname,
        Field::Company => Ours::Company,
        Field::Department => Ours::Department,
        Field::JobTitle => Ours::JobTitle,
        Field::HomePage => Ours::Pages,
        Field::Emails => Ours::Emails,
        Field::ChatAddresses => Ours::Chats,
        Field::BusinessPhones | Field::HomePhones | Field::MobilePhone => Ours::Phones,
        Field::BusinessAddress | Field::HomeAddress | Field::OtherAddress => Ours::Addresses,
        Field::Birthday => Ours::Birthday,
        Field::Notes => Ours::Notes,
        _ => return None,
    })
}

fn phones<'a>(
    numbers: impl IntoIterator<Item = &'a String>,
    label: &ContactLabel,
) -> Vec<ContactPhone> {
    let numbers = numbers.into_iter().filter(|number| !number.is_empty());
    let phones = numbers.map(|number| ContactPhone {
        number: number.clone(),
        label: label.clone(),
        is_preferred: false,
    });
    phones.collect()
}

fn postal(address: &PostalAddress, label: ContactLabel) -> Option<ContactPostal> {
    (!address.is_empty()).then(|| ContactPostal {
        po_box: String::new(),
        extended: String::new(),
        street: address.street.clone(),
        city: address.city.clone(),
        region: address.state.clone(),
        code: address.postal_code.clone(),
        country: address.country.clone(),
        label,
    })
}

fn birthday(day: CalendarDate) -> Option<ContactDay> {
    let (year, month, day) = day.year_month_day();
    let year = u16::try_from(year).ok()?;
    let day = Birthday::new(Some(year), month.try_into().ok()?, day.try_into().ok()?)?;
    Some(ContactDay::Day(day))
}

fn card(said: &Card) -> ContactCard {
    let name = PersonName {
        given: said.given_name.clone(),
        middle: said.middle_name.clone(),
        family: said.surname.clone(),
        prefix: said.title.clone(),
        suffix: said.suffix.clone(),
    };
    let emails = said.emails.iter().map(|email| ContactEmail {
        address: email.address.clone(),
        label: ContactLabel::Other,
        is_preferred: false,
    });
    let addresses = [
        postal(&said.business_address, ContactLabel::Work),
        postal(&said.home_address, ContactLabel::Home),
        postal(&said.other_address, ContactLabel::Other),
    ];
    let page = (!said.home_page.is_empty()).then(|| ContactPage {
        address: said.home_page.clone(),
        label: ContactLabel::Work,
    });
    let chats = said.chat_addresses.iter().map(|address| ContactChat {
        address: address.clone(),
        service: String::new(),
        label: ContactLabel::Other,
    });
    ContactCard {
        name: words::name(&words::to_name(&name), &said.display_name, &said.company),
        nickname: said.nick_name.clone(),
        company: said.company.clone(),
        department: said.department.clone(),
        job_title: said.job_title.clone(),
        emails: emails.collect(),
        phones: [
            phones(&said.business_phones, &ContactLabel::Work),
            phones([&said.mobile_phone], &ContactLabel::Mobile),
            phones(&said.home_phones, &ContactLabel::Home),
        ]
        .concat(),
        addresses: addresses.into_iter().flatten().collect(),
        pages: page.into_iter().collect(),
        chats: chats.collect(),
        birthday: said.birthday.and_then(birthday).unwrap_or_default(),
        notes: said.notes.clone(),
    }
}

/// A list that holds only so many. One that was longer before can stay so.
fn check_length(
    field: ContactField,
    now: usize,
    before: usize,
    most: usize,
) -> Result<(), ContactRefusal> {
    if now > most.max(before) {
        return Err(ContactRefusal::TooMany { field, most });
    }
    Ok(())
}

fn say_emails(card: &mut Card, wished: &[ContactEmail]) -> Result<(), ContactRefusal> {
    let field = ContactField::Emails;
    let mut wished: Vec<_> = wished.iter().collect();
    // The first is the one to write to.
    wished.sort_by_key(|one| !one.is_preferred);
    let mut emails = Vec::with_capacity(wished.len());
    for one in wished {
        if one.label != ContactLabel::Other {
            return Err(ContactRefusal::Unsupported(field));
        }
        let address = words::line(&one.address);
        if address.is_empty() {
            continue;
        }
        let key = address_key(&address);
        let known = card
            .emails
            .iter()
            .find(|email| address_key(&email.address) == key);
        if address.parse::<EmailAddress>().is_err() {
            return Err(ContactRefusal::NotAnAddress);
        }
        emails.push(Mailbox {
            name: known.map(|known| known.name.clone()).unwrap_or_default(),
            address,
        });
    }
    check_length(field, emails.len(), card.emails.len(), LIMITS.emails)?;
    card.emails = emails;
    Ok(())
}

fn say_phones(card: &mut Card, wished: &[ContactPhone]) -> Result<(), ContactRefusal> {
    let field = ContactField::Phones;
    let mut wished: Vec<_> = wished.iter().collect();
    // Which one to call can only be said by the order.
    wished.sort_by_key(|one| !one.is_preferred);
    let (mut work, mut home, mut mobile) = (Vec::new(), Vec::new(), Vec::new());
    for one in wished {
        let list = match one.label {
            ContactLabel::Work => &mut work,
            ContactLabel::Home => &mut home,
            ContactLabel::Mobile => &mut mobile,
            _ => return Err(ContactRefusal::Unsupported(field)),
        };
        let number = words::line(&one.number);
        if !number.is_empty() {
            list.push(number);
        }
    }
    let (before, most) = (card.business_phones.len(), LIMITS.business_phones);
    check_length(field, work.len(), before, most)?;
    let (before, most) = (card.home_phones.len(), LIMITS.home_phones);
    check_length(field, home.len(), before, most)?;
    check_length(field, mobile.len(), 1, 1)?;
    card.business_phones = work;
    card.home_phones = home;
    card.mobile_phone = mobile.pop().unwrap_or_default();
    Ok(())
}

fn say_addresses(card: &mut Card, wished: &[ContactPostal]) -> Result<(), ContactRefusal> {
    let field = ContactField::Addresses;
    let (mut work, mut home, mut other) = (None, None, None);
    for one in wished {
        let place = match one.label {
            ContactLabel::Work => &mut work,
            ContactLabel::Home => &mut home,
            ContactLabel::Other => &mut other,
            _ => return Err(ContactRefusal::Unsupported(field)),
        };
        // A post office box and a floor have no place of their own.
        let street = [&one.po_box, &one.extended, &one.street].map(|part| words::clean(part));
        let street = street.into_iter().filter(|part| !part.is_empty());
        let address = PostalAddress {
            street: street.collect::<Vec<_>>().join("\n"),
            city: words::clean(&one.city),
            state: words::clean(&one.region),
            postal_code: words::clean(&one.code),
            country: words::clean(&one.country),
        };
        if !address.is_empty() && place.replace(address).is_some() {
            return Err(ContactRefusal::TooMany { field, most: 1 });
        }
    }
    card.business_address = work.unwrap_or_default();
    card.home_address = home.unwrap_or_default();
    card.other_address = other.unwrap_or_default();
    Ok(())
}

fn say_page(card: &mut Card, wished: &[ContactPage]) -> Result<(), ContactRefusal> {
    let field = ContactField::Pages;
    let is_kept = |page: &&ContactPage| !page.address.trim().is_empty();
    let pages: Vec<_> = wished.iter().filter(is_kept).collect();
    check_length(field, pages.len(), 1, 1)?;
    let is_works =
        |page: &&ContactPage| matches!(page.label, ContactLabel::Work | ContactLabel::Other);
    if !pages.iter().all(is_works) {
        return Err(ContactRefusal::Unsupported(field));
    }
    let page = pages.first();
    card.home_page = page.map_or_else(String::new, |page| words::line(&page.address));
    Ok(())
}

fn say_chats(card: &mut Card, wished: &[ContactChat]) -> Result<(), ContactRefusal> {
    let field = ContactField::Chats;
    let is_plain = |one: &ContactChat| one.label == ContactLabel::Other && one.service.is_empty();
    if !wished.iter().all(is_plain) {
        return Err(ContactRefusal::Unsupported(field));
    }
    let chats = wished.iter().map(|one| words::line(&one.address));
    let chats: Vec<_> = chats.filter(|chat| !chat.is_empty()).collect();
    let before = card.chat_addresses.len();
    check_length(field, chats.len(), before, LIMITS.chat_addresses)?;
    card.chat_addresses = chats;
    Ok(())
}

/// A card with what is wished.
fn say(card: &mut Card, wish: ContactWish) -> Result<(), ContactRefusal> {
    if let Some(name) = &wish.name {
        let name = words::to_name(name);
        card.given_name = name.given;
        card.middle_name = name.middle;
        card.surname = name.family;
        card.title = name.prefix;
        card.suffix = name.suffix;
        // It is shown under its new name, whatever the old one was made of.
        card.display_name = card.name_of_parts();
    }
    if let Some(name) = wish.nickname {
        card.nick_name = name;
    }
    if let Some(company) = wish.company {
        if card.display_name == card.company {
            card.display_name.clone_from(&company);
        }
        card.company = company;
    }
    if let Some(department) = wish.department {
        card.department = department;
    }
    if let Some(job) = wish.job_title {
        card.job_title = job;
    }
    if let Some(emails) = &wish.emails {
        say_emails(card, emails)?;
    }
    if let Some(phones) = &wish.phones {
        say_phones(card, phones)?;
    }
    if let Some(addresses) = &wish.addresses {
        say_addresses(card, addresses)?;
    }
    if let Some(pages) = &wish.pages {
        say_page(card, pages)?;
    }
    if let Some(chats) = &wish.chats {
        say_chats(card, chats)?;
    }
    if let Some(notes) = wish.notes {
        card.notes = notes;
    }
    let unsupported = ContactRefusal::Unsupported(ContactField::Birthday);
    match wish.birthday {
        None => {}
        Some(ContactDay::Unsaid) => card.birthday = None,
        Some(ContactDay::Day(day)) => {
            // Outlook keeps none without its year.
            let year = day.year().ok_or(unsupported)?;
            let day = CalendarDate::new(year, day.month(), day.day());
            card.birthday = Some(day.ok_or(unsupported)?);
        }
        Some(ContactDay::Words(_)) => return Err(unsupported),
    }
    if card.display_name.is_empty() {
        // Outlook would show an empty row.
        card.display_name = self::card(card).shown_name();
    }
    Ok(())
}

/// Whether nothing of a card is kept only by something near it: which number to call, a post office box. The one page there is
/// room for is that of the company.
fn is_said(wished: &ContactCard) -> bool {
    let is_postal = |one: &ContactPostal| one.po_box.is_empty() && one.extended.is_empty();
    !wished.phones.iter().any(|one| one.is_preferred)
        && wished.addresses.iter().all(is_postal)
        && wished
            .pages
            .iter()
            .all(|one| one.label == ContactLabel::Work)
}

pub(super) fn read_kept(kept: &Kept, id: &RemoteId) -> Result<Record, ContactRefusal> {
    Record::from_stored(kept.as_str())
        .ok()
        .filter(|record| record.id.as_str() == id.as_str())
        .ok_or(ContactRefusal::Kept)
}

/// The contact as the user saw it, with what they wrote themselves since. Outlook makes some fields of others: what it sorts somebody by
/// changes with the name, and with the company where there is no name.
fn read_seen(seen: &Seen<ContactField>, id: &RemoteId) -> Result<Record, ContactRefusal> {
    use ContactField as Ours;
    let mut record = read_kept(&seen.first, id)?;
    for own in &seen.own {
        let answer = read_kept(&own.answer, id)?;
        let is_made_of = |others: &[Ours]| own.fields.iter().any(|field| others.contains(field));
        let is_shown_by_itself = answer.card.display_name == card(&answer.card).shown_name();
        let is_ours = |field: &Field| match field {
            Field::DisplayName if is_shown_by_itself => true,
            Field::Initials | Field::SpokenGivenName | Field::SpokenSurname => {
                is_made_of(&[Ours::Name])
            }
            Field::SpokenCompany => is_made_of(&[Ours::Company]),
            Field::FileAs => is_made_of(&[Ours::Name, Ours::Company]),
            field => field_of(*field).is_some_and(|field| own.fields.contains(&field)),
        };
        let fields = Field::ALL.iter().copied().filter(is_ours);
        record.take_over(&fields.collect::<Vec<_>>(), &answer);
    }
    Ok(record)
}

fn in_part(record: &Record) -> Vec<ContactField> {
    let fields = record.in_part.iter();
    let mut fields: Vec<_> = fields.filter_map(|field| field_of(*field)).collect();
    fields.sort_unstable();
    fields.dedup();
    fields
}

fn stored(record: &Record) -> Option<StoredContact> {
    let card = card(&record.card);
    let shown = &record.card.display_name;
    let groups = record.card.groups.iter().map(|group| words::line(group));
    Some(StoredContact {
        contact: ContactRecord {
            id: remote_id(record.id.as_str())?,
            uid: None,
            shown_name: if shown.is_empty() {
                card.shown_name()
            } else {
                shown.clone()
            },
            card,
            groups: groups
                .filter(|name| !name.is_empty())
                .map(GroupKey::Name)
                .collect(),
            is_favourite: false,
            in_part: in_part(record),
            more: Vec::new(),
            written_at: None,
        },
        kept: Kept::new(record.to_stored()),
    })
}

fn news(record: &Record) -> Vec<ContactNews> {
    let stored = stored(record).map(Box::new);
    stored.map(ContactNews::Contact).into_iter().collect()
}

/// What a round says, and how much of it does not say whom it is about.
fn read(changes: &[ContactChange]) -> (Vec<ContactNews>, usize) {
    let mut unnamed = 0;
    let mut all = Vec::with_capacity(changes.len());
    for change in changes {
        let one: Vec<ContactNews> = match change {
            ContactChange::Upsert(record) => news(record),
            ContactChange::Removed { id, .. } => {
                let id = remote_id(id.as_str());
                id.map(ContactNews::Removed).into_iter().collect()
            }
            ContactChange::Incomplete(id) => {
                let id = remote_id(id.as_str());
                id.map(ContactNews::Unreadable).into_iter().collect()
            }
            ContactChange::Unreadable { id } => {
                let id = id.as_ref().and_then(|id| remote_id(id.as_str()));
                id.map(ContactNews::Unreadable).into_iter().collect()
            }
        };
        unnamed += usize::from(one.is_empty());
        all.extend(one);
    }
    (all, unnamed)
}

/// What a call does to the groups one of its people is in. `None` when it is so already.
type Regroup<'a> = dyn Fn(&[String]) -> Option<Vec<String>> + Send + Sync + 'a;

fn joined(groups: &[String], name: &str) -> Option<Vec<String>> {
    let is_in = groups.iter().any(|group| is_same_group(group, name));
    (!is_in).then(|| [groups, &[name.to_owned()]].concat())
}

fn left(groups: &[String], name: &str) -> Option<Vec<String>> {
    let others = groups.iter().filter(|group| !is_same_group(group, name));
    let others: Vec<_> = others.cloned().collect();
    (others.len() < groups.len()).then_some(others)
}

/// Somebody who left it meanwhile does not join it by its new name.
fn renamed(groups: &[String], from: &str, to: &str) -> Option<Vec<String>> {
    let mut after: Vec<String> = Vec::with_capacity(groups.len());
    for group in groups {
        let name = if is_same_group(group, from) {
            to
        } else {
            group
        };
        if !after.iter().any(|known| is_same_group(known, name)) {
            after.push(name.to_owned());
        }
    }
    (after != groups).then_some(after)
}

impl<M> Microsoft<M> {
    pub(super) const fn new(client: GraphClient<M>, account: AccountKind) -> Self {
        Self { client, account }
    }

    pub(super) const fn abilities(&self) -> ContactAbilities {
        abilities(self.account)
    }
}

impl<M: AccessTokens> Microsoft<M> {
    pub(super) async fn places(&self) -> Result<PlaceList, ContactError> {
        let main = self.client.main_contact_folder().await?;
        let folders = self.client.contact_folders().await?;
        let record = |id: &str, name: String, is_main| {
            Some(ContactPlaceRecord {
                id: remote_id(id)?,
                name,
                is_main,
                rights: ContactRights {
                    add: true,
                    change: true,
                    delete: true,
                },
            })
        };
        let mut all = vec![record(MAIN, String::new(), true)];
        for folder in folders {
            if Some(&folder.id) != main.as_ref() {
                all.push(record(folder.id.as_str(), folder.name, false));
            }
        }
        let count = all.len();
        let places: Vec<_> = all.into_iter().flatten().collect();
        Ok(PlaceList {
            unreadable: count - places.len(),
            places,
        })
    }

    pub(super) async fn round(
        &self,
        id: &RemoteId,
        cursor: Option<&Cursor>,
    ) -> Result<ContactRound, ContactError> {
        let (folder, link) = match (cursor.and_then(Cursor::read), place(id)?) {
            (Some(Mark::Microsoft { folder, link }), _) => (
                ContactFolderId::from_stored(&folder),
                DeltaLink::from_stored(&link).ok(),
            ),
            (_, ContactPlace::Folder(folder)) => (Some(folder), None),
            (_, ContactPlace::Main) => (self.client.main_contact_folder().await?, None),
        };
        let Some(folder) = folder else {
            return Ok(ContactRound {
                news: Vec::new(),
                cursor: Cursor::write(&Mark::MicrosoftEmpty)?,
                is_full: true,
                begins: true,
                unnamed: 0,
                has_more: false,
                stuck: Vec::new(),
            });
        };
        let mut is_full = link.is_none();
        let round = match self.client.contact_round(&folder, link.as_ref()).await {
            Err(error) if !is_full && error.kind() == my_mail_graph::ErrorKind::DeltaExpired => {
                is_full = true;
                self.client.contact_round(&folder, None).await?
            }
            round => round?,
        };
        let changes = round.changes;
        let (news, unnamed) = aside(move || read(&changes)).await?;
        Ok(ContactRound {
            news,
            cursor: Cursor::write(&Mark::Microsoft {
                folder: folder.as_str().to_owned(),
                link: round.delta_link.as_str().to_owned(),
            })?,
            is_full,
            begins: is_full,
            unnamed,
            has_more: false,
            stuck: Vec::new(),
        })
    }

    pub(super) async fn contact(
        &self,
        at: &RemoteId,
        id: &RemoteId,
    ) -> Result<ContactNews, ContactError> {
        let found = self.find(&place(at)?, &contact_id(id)?).await?;
        let Some((_, record)) = found else {
            return Ok(ContactNews::Removed(id.clone()));
        };
        let stored = stored(&record).ok_or(ContactRefusal::Invalid("a contact without an id"))?;
        Ok(ContactNews::Contact(Box::new(stored)))
    }

    pub(super) async fn write(
        &self,
        call: &ContactCall,
        from: Option<&Seen<ContactField>>,
        attempt: Attempt,
    ) -> Result<ContactOutcome, ContactError> {
        let kept = |id| read_seen(from.ok_or(ContactRefusal::Kept)?, id);
        let at = place(&call.place)?;
        match &call.work {
            ContactWork::Create { key, card, groups } => {
                self.create(&at, key, card, groups, attempt).await
            }
            ContactWork::Change { id, wish } => self.change(&at, kept(id)?, wish).await,
            ContactWork::Delete { id } => self.delete(&at, &kept(id)?, id).await,
            ContactWork::Favourite { .. } => Err(ContactRefusal::NoSuchThing("favourites").into()),
            ContactWork::CreateGroup { name, members, .. } => {
                if members.is_empty() {
                    return Err(ContactRefusal::EmptyGroup.into());
                }
                let name = words::line(name);
                let join = |groups: &[String]| joined(groups, &name);
                self.regroup(&[(members, &join)]).await
            }
            ContactWork::RenameGroup {
                group, to, members, ..
            } => {
                let (from, to) = (group_name(group)?, words::line(to));
                let rename = |groups: &[String]| renamed(groups, &from, &to);
                self.regroup(&[(members, &rename)]).await
            }
            ContactWork::DeleteGroup { group, members } => {
                let name = group_name(group)?;
                let leave = |groups: &[String]| left(groups, &name);
                self.regroup(&[(members, &leave)]).await
            }
            ContactWork::ChangeMembers { group, join, leave } => {
                let name = group_name(group)?;
                let joins = |groups: &[String]| joined(groups, &name);
                let leaves = |groups: &[String]| left(groups, &name);
                self.regroup(&[(join, &joins), (leave, &leaves)]).await
            }
        }
    }

    /// A contact, and where it can be reached. Somebody can have moved it to another folder: then it is not gone.
    async fn find(
        &self,
        place: &ContactPlace,
        id: &ContactId,
    ) -> Result<Option<(ContactPlace, Record)>, ContactError> {
        if let Some(record) = self.client.contact(place, id).await? {
            return Ok(Some((place.clone(), record)));
        }
        if *place == ContactPlace::Main {
            return Ok(None);
        }
        // Without a folder an id is looked for in all of them.
        let record = self.client.contact(&ContactPlace::Main, id).await?;
        Ok(record.map(|record| (ContactPlace::Main, record)))
    }

    async fn create(
        &self,
        place: &ContactPlace,
        key: &NewItemKey,
        wished: &ContactCard,
        groups: &[GroupKey],
        attempt: Attempt,
    ) -> Result<ContactOutcome, ContactError> {
        let name = TransactionId::from_stored(&key.id());
        let name = name.ok_or(ContactRefusal::Invalid("no key of a new contact"))?;
        let mut new = Card::default();
        let wish = ContactWish::all_of(wished);
        say(&mut new, wish.clone())?;
        new.groups = groups.iter().map(group_name).collect::<Result<_, _>>()?;
        let there = match attempt {
            Attempt::First => None,
            Attempt::Again { .. } => self.client.settle_new_contact(place, &name).await?,
        };
        let record = match there {
            Some(record) => record,
            None => self.client.create_contact(place, &new, &name).await?,
        };
        let is_as_wished = is_as_wished(&card(&record.card), &card(&new), &wish);
        let there = &record.card.groups;
        let mut groups = new.groups.iter();
        let is_in = groups.all(|name| there.iter().any(|group| is_same_group(group, name)));
        Ok(done(
            news(&record),
            is_as_wished && is_said(wished) && is_in,
        ))
    }

    async fn change(
        &self,
        place: &ContactPlace,
        mut seen: Record,
        wish: &ContactWish,
    ) -> Result<ContactOutcome, ContactError> {
        check_change(&card(&seen.card), &in_part(&seen), wish)?;
        let mut place = place.clone();
        for _ in 0..LOOKS {
            let before = card(&seen.card);
            let mut wanted = seen.card.clone();
            say(&mut wanted, wish.beyond(&before))?;
            let now = match self.client.change_contact(&place, &seen, &wanted).await? {
                Outcome::Gone => {
                    let Some((there, _)) = self.find(&place, &seen.id).await? else {
                        return Ok(ContactOutcome::Gone);
                    };
                    place = there;
                    continue;
                }
                Outcome::Changed(now) => {
                    let is_as_wished = is_as_wished(&card(&now.card), &card(&wanted), wish);
                    let is_said = is_said(&ContactCard::default().with(wish));
                    return Ok(done(news(&now), is_as_wished && is_said));
                }
                Outcome::ChangedElsewhere { now, .. } => now,
            };
            let fields = in_the_way(wish, &before, &card(&now.card), &in_part(&now));
            if !fields.is_empty() {
                return Ok(ContactOutcome::ChangedElsewhere {
                    news: news(&now),
                    fields,
                });
            }
            seen = *now;
        }
        // Somebody changes it all the time.
        Ok(ContactOutcome::ChangedElsewhere {
            news: news(&seen),
            fields: wish.fields(),
        })
    }

    async fn delete(
        &self,
        place: &ContactPlace,
        seen: &Record,
        id: &RemoteId,
    ) -> Result<ContactOutcome, ContactError> {
        if let Some((place, now)) = self.find(place, &seen.id).await? {
            // Which groups it is in says nothing about whether it is wanted.
            let changed = now.card.differences(&seen.card);
            if changed.iter().any(|field| *field != Field::Groups) {
                return Ok(ContactOutcome::ChangedElsewhere {
                    fields: card(&seen.card).differences(&card(&now.card)),
                    news: news(&now),
                });
            }
            self.client.delete_contact(&place, &seen.id).await?;
        }
        Ok(done(vec![ContactNews::Removed(id.clone())], true))
    }

    /// Changes the groups of people, one after the other. What was done stays done when a later one fails, and the same call
    /// goes on where it stopped.
    async fn regroup(
        &self,
        work: &[(&Vec<Member>, &Regroup<'_>)],
    ) -> Result<ContactOutcome, ContactError> {
        let mut saved = ContactSaved {
            news: Vec::new(),
            is_as_wished: true,
            missing: Vec::new(),
        };
        for (members, change) in work {
            for member in *members {
                let id = contact_id(&member.id)?;
                let found = self.find(&place(&member.place)?, &id).await?;
                let Some((place, now)) = found else {
                    saved.missing.push(member.id.clone());
                    continue;
                };
                let Some(groups) = change(&now.card.groups) else {
                    saved.news.extend(news(&now));
                    continue;
                };
                let mut wanted = now.card.clone();
                wanted.groups = groups;
                match self.client.change_contact(&place, &now, &wanted).await? {
                    Outcome::Changed(now) => {
                        saved.is_as_wished &= change(&now.card.groups).is_none();
                        saved.news.extend(news(&now));
                    }
                    // It is asked for again: whoever was there already is found so, and nothing is said to be done that is not.
                    Outcome::ChangedElsewhere { .. } => {
                        return Err(my_mail_graph::GraphError::CheckAgain.into());
                    }
                    Outcome::Gone => saved.missing.push(member.id.clone()),
                }
            }
        }
        saved.is_as_wished &= saved.missing.is_empty();
        Ok(ContactOutcome::Done(saved))
    }

    pub(super) async fn search_directory(
        &self,
        query: &str,
    ) -> Result<DirectoryAnswer, ContactError> {
        let found = match self.client.search_directory(query, MOST_FOUND).await {
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::AccessDenied => {
                return Err(ContactError::DirectoryClosed(error));
            }
            found => found?,
        };
        let people = found.people.into_iter().map(|person| {
            let address = person.mailbox.address.parse::<EmailAddress>();
            let addresses: Vec<EmailAddress> = address.into_iter().collect();
            let card = ContactCard {
                name: PersonName {
                    given: person.given_name,
                    family: person.surname,
                    ..PersonName::default()
                },
                emails: super::directory_emails(&addresses, &ContactLabel::Other),
                ..ContactCard::default()
            };
            super::found(person.mailbox.name, card)
        });
        Ok(DirectoryAnswer {
            people: people.collect(),
            is_cut: found.is_cut,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn groups_change_by_name_and_nobody_joins_by_a_new_name() {
        assert_eq!(joined(&names("a b"), "B"), None);
        assert_eq!(joined(&names("a"), "b"), Some(names("a b")));
        assert_eq!(left(&names("a b"), "A"), Some(names("b")));
        assert_eq!(left(&names("a"), "b"), None);
        for (groups, from, to, after) in [
            ("a b", "a", "c", Some("c b")),
            ("a b", "a", "b", Some("b")),
            ("a b", "a", "A", Some("A b")),
            ("A b", "a", "A", None),
            ("b", "a", "c", None),
            ("c", "a", "c", None),
            ("a c", "a", "c", Some("c")),
        ] {
            let result = renamed(&names(groups), from, to);
            assert_eq!(result, after.map(names), "{groups}: {from} to {to}");
        }
    }

    #[test]
    fn an_address_keeps_the_name_beside_it_however_it_is_written() {
        let there = |name: &str, address: &str| Mailbox {
            name: name.to_owned(),
            address: address.to_owned(),
        };
        let mut card = Card {
            emails: vec![
                there("Lena at work", "lena@m\u{fc}nchen.example"),
                there("Kim", "kim@example.com"),
            ],
            ..Card::default()
        };
        let wish = |address: &str| ContactEmail {
            address: address.to_owned(),
            label: ContactLabel::Other,
            is_preferred: false,
        };
        let wished = [
            wish("Lena@xn--mnchen-3ya.example"),
            wish("\u{212a}im@example.com"),
        ];
        assert_eq!(say_emails(&mut card, &wished), Ok(()));
        let names: Vec<_> = card.emails.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["Lena at work", ""]);
        assert_eq!(card.emails[0].address, "Lena@xn--mnchen-3ya.example");
    }

    #[test]
    fn what_outlook_cannot_keep_is_refused() {
        let wish = ContactWish::default;
        let phones = |labels: &[ContactLabel]| {
            let phones = labels.iter().map(|label| ContactPhone {
                number: "+49 30 555".to_owned(),
                label: label.clone(),
                is_preferred: false,
            });
            ContactWish {
                phones: Some(phones.collect()),
                ..wish()
            }
        };
        let day = |day| ContactWish {
            birthday: Some(day),
            ..wish()
        };
        let pages = |label: ContactLabel, count| ContactWish {
            pages: Some(vec![
                ContactPage {
                    address: "https://example.com".to_owned(),
                    label,
                };
                count
            ]),
            ..wish()
        };
        let chat = ContactWish {
            chats: Some(vec![ContactChat {
                address: "lena".to_owned(),
                service: "xmpp".to_owned(),
                label: ContactLabel::Other,
            }]),
            ..wish()
        };
        let (work, mobile) = (ContactLabel::Work, ContactLabel::Mobile);
        let many = |field, most| ContactRefusal::TooMany { field, most };
        let no = ContactRefusal::Unsupported;
        let three = [work.clone(), work.clone(), work.clone()];
        for (wish, refusal) in [
            (phones(&[ContactLabel::Pager]), no(ContactField::Phones)),
            (
                phones(&[mobile.clone(), mobile]),
                many(ContactField::Phones, 1),
            ),
            (phones(&three), many(ContactField::Phones, 2)),
            (
                day(ContactDay::Day(Birthday::new(None, 2, 2).unwrap())),
                no(ContactField::Birthday),
            ),
            (
                day(ContactDay::Words("spring".to_owned())),
                no(ContactField::Birthday),
            ),
            (pages(ContactLabel::Home, 1), no(ContactField::Pages)),
            (pages(work, 2), many(ContactField::Pages, 1)),
            (chat, no(ContactField::Chats)),
        ] {
            let fields = wish.fields();
            assert_eq!(say(&mut Card::default(), wish), Err(refusal), "{fields:?}");
        }
        // Three were there before, by another program.
        let mut card = Card {
            business_phones: names("1 2 3"),
            ..Card::default()
        };
        assert_eq!(say(&mut card, phones(&three)), Ok(()));
    }
}
