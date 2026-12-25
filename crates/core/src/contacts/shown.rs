//! What the store has, as the interface is told it: lists, pages, the small card, and what stopped.

use std::collections::HashSet;

use my_mail_model::{
    AccountId, ContactAbilities, ContactCard, ContactField, ContactGroupId, ContactGroups,
    ContactId, ContactMore, ContactRecord, ContactWork, Timestamp, address_key,
};
use my_mail_store::{
    ContactOrder, ContactRow, ContactStands, ContactsOf, FATE_UNKNOWN, ItemCall, ItemState,
    KnownPerson, OpenContact, OpenGroup, PLACE_GONE, ShownGroup, Store, StoreError, WaitingItem,
    fields_changed_elsewhere,
};

use super::accounts::Accounts;
use super::form::{Base, Own, united};
use super::view::{
    GroupAddress, GroupChoice, GroupPage, KnownCard, Listed, Listing, MOST_TWINS, Opened, Page,
    Part, PersonCard, PersonPage, Row, Star, Stopped, Twin, Unsaved, Wanted, Why, marks,
};

/// A search shows so many people.
pub(super) const MOST_FOUND: u32 = 200;
/// Texts of so many rows are read at once at most.
const MOST_ROWS: u32 = 500;
/// So many of the latest messages, files and meetings stand on a page.
const LATELY: u32 = 3;

/// A list that is open.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Asked {
    pub(super) request: u64,
    pub(super) of: Listing,
    pub(super) from: u32,
    pub(super) most: u32,
}

/// The store's name for a list it keeps.
const fn kept(of: &Listing) -> Option<ContactsOf> {
    match of {
        Listing::Everybody => Some(ContactsOf::All),
        Listing::Favourites => Some(ContactsOf::Favourites),
        Listing::Account(account) => Some(ContactsOf::Account(*account)),
        Listing::Group(group) => Some(ContactsOf::Group(*group)),
        Listing::Unsaved | Listing::Found(_) => None,
    }
}

/// The open list, with the rows that are in sight. `unsaved`: whom one wrote to.
pub(super) async fn listed(
    store: &Store,
    asked: &Asked,
    order: ContactOrder,
    unsaved: &[Unsaved],
) -> Result<Listed, StoreError> {
    let most = asked.most.min(MOST_ROWS);
    let mut listed = Listed {
        request: asked.request,
        of: asked.of.clone(),
        total: 0,
        letters: Vec::new(),
        from: asked.from,
        rows: Vec::new(),
        groups: Vec::new(),
        is_cut: false,
    };
    let in_sight = |rows: Vec<Row>| -> Vec<Row> {
        rows.into_iter()
            .skip(asked.from as usize)
            .take(most as usize)
            .collect()
    };
    if let Some(of) = kept(&asked.of) {
        listed.letters = store.contact_letters(of, order).await?;
        listed.total = listed.letters.iter().map(|(_, count)| count).sum();
        let rows = store.contact_list(of, order, asked.from, most).await?;
        listed.rows = rows.into_iter().map(Row::Person).collect();
    } else if let Listing::Found(text) = &asked.of {
        let mut found = store.find_contacts(text.clone(), MOST_FOUND + 1).await?;
        listed.is_cut = found.len() > MOST_FOUND as usize;
        found.truncate(MOST_FOUND as usize);
        listed.total = count(found.len());
        listed.rows = in_sight(found.into_iter().map(Row::Person).collect());
        listed.groups = store.contact_groups().await?;
        listed.groups.retain(|group| is_called(&group.name, text));
    } else {
        listed.total = count(unsaved.len());
        listed.rows = in_sight(unsaved.iter().cloned().map(Row::Unsaved).collect());
    }
    Ok(listed)
}

pub(super) fn count(all: usize) -> u32 {
    u32::try_from(all).unwrap_or(u32::MAX)
}

/// Whether every word that was typed begins one of a name.
pub(super) fn is_called(name: &str, typed: &str) -> bool {
    let mut words = typed.split_whitespace().peekable();
    words.peek().is_some() && words.all(|word| !marks(name, word).is_empty())
}

/// Where somebody stands in an open list.
pub(super) async fn position(
    store: &Store,
    contact: ContactId,
    of: &Listing,
    order: ContactOrder,
) -> Result<Option<u32>, StoreError> {
    if let Some(of) = kept(of) {
        return store.contact_position(contact, of, order).await;
    }
    let Listing::Found(text) = of else {
        return Ok(None);
    };
    let found = store.find_contacts(text.clone(), MOST_FOUND).await?;
    let parts = store.open_person(contact).await?;
    let is_theirs = |row: &ContactRow| parts.iter().any(|part| part.id == row.contact);
    Ok(found.iter().position(is_theirs).map(count))
}

/// The contacts of a person, as a form and a page put them together.
pub(super) fn owns(accounts: &Accounts, parts: &[OpenContact]) -> Vec<Own> {
    let parts = accounts.known_parts(parts);
    parts.map(|(part, _, can)| own(part, can)).collect()
}

pub(super) fn own(part: &OpenContact, can: ContactAbilities) -> Own {
    Own {
        contact: Some(part.id),
        can,
        card: part.record.card.clone(),
        locked: part.record.in_part.clone(),
    }
}

/// What all contacts of a person say together, each thing once.
pub(super) fn together(accounts: &Accounts, parts: &[OpenContact]) -> ContactCard {
    ContactCard::from(&Base::new(owns(accounts, parts), None).card)
}

fn star(accounts: &Accounts, parts: &[OpenContact]) -> Star {
    Star {
        is_on: parts.iter().any(is_favourite),
        is_here: accounts
            .known_parts(parts)
            .any(|(_, _, can)| !can.favourites),
    }
}

pub(super) const fn is_favourite(part: &OpenContact) -> bool {
    part.record.is_favourite || part.is_star_here
}

/// What a contact says beside what is shown of all of them: a second note, and what another account says otherwise. Nothing of it is written
/// over when what is shown is changed.
fn said_beside(record: &ContactRecord, shown: &ContactCard) -> Vec<ContactMore> {
    let own = &record.card;
    let texts = [
        (ContactField::Name, own.name.full(), shown.name.full()),
        (
            ContactField::Nickname,
            own.nickname.clone(),
            shown.nickname.clone(),
        ),
        (
            ContactField::Company,
            own.company.clone(),
            shown.company.clone(),
        ),
        (
            ContactField::Department,
            own.department.clone(),
            shown.department.clone(),
        ),
        (
            ContactField::JobTitle,
            own.job_title.clone(),
            shown.job_title.clone(),
        ),
        (ContactField::Notes, own.notes.clone(), shown.notes.clone()),
    ];
    let other = texts
        .into_iter()
        .filter(|(_, own, shown)| !own.trim().is_empty() && own.trim() != shown.trim());
    let other = other.map(|(field, text, _)| ContactMore { field, text });
    other.chain(record.more.iter().cloned()).collect()
}

/// The page of whoever is open.
pub(super) async fn page(
    store: &Store,
    accounts: &Accounts,
    opened: &Opened,
    waiting: &[WaitingItem],
    now: Timestamp,
) -> Result<Page, StoreError> {
    let page = match opened {
        Opened::Person(contact) => person(store, accounts, *contact, waiting, now)
            .await?
            .map(|page| Page::Person(Box::new(page))),
        Opened::Group(group) => self::group(store, accounts, *group, waiting)
            .await?
            .map(Page::Group),
        Opened::Unsaved(address) => {
            let person = unsaved_at(store, address).await?;
            let lately = store
                .lately_with(vec![address.clone()], now, LATELY)
                .await?;
            Some(Page::Unsaved { person, lately })
        }
    };
    Ok(page.unwrap_or_else(|| Page::Gone(opened.clone())))
}

/// Whoever has an address, as their mail says it.
async fn unsaved_at(store: &Store, address: &str) -> Result<Unsaved, StoreError> {
    let known = store.known_people(super::hub::MOST_KNOWN).await?;
    Ok(among(&known, address))
}

fn among(known: &[KnownPerson], address: &str) -> Unsaved {
    let key = address_key(address);
    let same = |one: &&KnownPerson| one.address.key() == key;
    known.iter().find(same).map_or_else(
        || Unsaved {
            name: String::new(),
            address: address.to_owned(),
        },
        Unsaved::from,
    )
}

async fn person(
    store: &Store,
    accounts: &Accounts,
    contact: ContactId,
    waiting: &[WaitingItem],
    now: Timestamp,
) -> Result<Option<PersonPage>, StoreError> {
    let parts = store.open_person(contact).await?;
    let Some(first) = parts
        .iter()
        .find(|part| part.id == contact)
        .or(parts.first())
    else {
        return Ok(None);
    };
    let card = together(accounts, &parts);
    let shown = card.clone();
    let addresses = card.emails.iter().map(|email| email.address.clone());
    let lately = store.lately_with(addresses.collect(), now, LATELY).await?;
    let mut stopped = Vec::new();
    for item in waiting {
        if item
            .contact
            .is_some_and(|id| parts.iter().any(|part| part.id == id))
            && let Some(one) = self::stopped(store, item).await?
        {
            stopped.push(one);
        }
    }
    Ok(Some(PersonPage {
        contact: first.id,
        name: card.shown_name(),
        star: star(accounts, &parts),
        parts: accounts
            .known_parts(&parts)
            .map(|(part, book, _)| Part {
                contact: part.id,
                place: book.place.clone(),
                groups: part.groups.clone(),
                waits: part.waits,
                more: said_beside(&part.record, &shown),
                is_loading: part.has_to_be_read && part.stuck_since.is_none(),
                stuck_since: part.stuck_since,
            })
            .collect(),
        card,
        stopped,
        lately,
    }))
}

/// Whom mail to a group reaches, each address once, and who has none.
pub(super) async fn members(
    store: &Store,
    group: &OpenGroup,
) -> Result<(Vec<GroupAddress>, Vec<(ContactId, String)>), StoreError> {
    let of = ContactsOf::Group(group.group.id);
    let rows = store
        .contact_list(of, ContactOrder::FirstName, 0, u32::MAX)
        .await?;
    let mut addresses: Vec<GroupAddress> = Vec::new();
    let mut without = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |one: GroupAddress| {
        if seen.insert(address_key(&one.address)) {
            addresses.push(one);
        }
    };
    for row in rows {
        if row.address.is_empty() {
            without.push((row.contact, row.name));
        } else {
            add(GroupAddress {
                contact: Some(row.contact),
                name: row.name,
                address: row.address,
            });
        }
    }
    for address in &group.others {
        add(GroupAddress {
            contact: None,
            name: String::new(),
            address: address.clone(),
        });
    }
    Ok((addresses, without))
}

async fn group(
    store: &Store,
    accounts: &Accounts,
    id: ContactGroupId,
    waiting: &[WaitingItem],
) -> Result<Option<GroupPage>, StoreError> {
    let Some(open) = store.open_contact_group(id).await? else {
        return Ok(None);
    };
    let (addresses, without_address) = members(store, &open).await?;
    let mut stopped = Vec::new();
    for item in waiting.iter().filter(|item| item.group == Some(id)) {
        stopped.extend(self::stopped(store, item).await?);
    }
    Ok(Some(GroupPage {
        addresses,
        without_address,
        ends_when_empty: matches!(open.key, my_mail_model::GroupKey::Name(_)),
        can_change: can_change(accounts, &open),
        group: open.group,
        stopped,
    }))
}

/// The groups these people could be in: of every account one of them has a contact in, where groups can be changed. And the accounts a new
/// one with some of them can be made in.
pub(super) async fn choices(
    store: &Store,
    accounts: &Accounts,
    contacts: Vec<ContactId>,
) -> Result<(Vec<GroupChoice>, Vec<AccountId>), StoreError> {
    let people = store.contacts_stand(contacts).await?;
    let there = |account: AccountId| {
        let is_there =
            |parts: &&Vec<ContactStands>| parts.iter().any(|part| part.account == account);
        people.iter().filter(is_there).count()
    };
    let mut choices = Vec::new();
    for group in store.contact_groups().await? {
        let of = there(group.account);
        if of == 0 {
            continue;
        }
        let Some(open) = store.open_contact_group(group.id).await? else {
            continue;
        };
        if !can_change(accounts, &open) {
            continue;
        }
        let is_in =
            |parts: &&Vec<ContactStands>| parts.iter().any(|part| part.groups.contains(&group.id));
        choices.push(GroupChoice {
            inside: count(people.iter().filter(is_in).count()),
            of: count(of),
            ends_when_empty: matches!(open.key, my_mail_model::GroupKey::Name(_)),
            group,
        });
    }
    let makes = |known: &&super::accounts::Known| {
        let rights =
            |book: &super::accounts::Book| book.place.rights.add || book.place.rights.change;
        known.is_shown
            && known
                .can
                .is_some_and(|can| can.groups != ContactGroups::None)
            && known.places.iter().any(rights)
            && there(known.account) > 0
    };
    let makes = accounts.0.iter().filter(makes);
    Ok((choices, makes.map(|known| known.account).collect()))
}

/// People of a group's account who are not in it, by what was typed, and whether there are more. An account has one row for each of its
/// contacts; what a search found are people, who may have another contact first.
pub(super) async fn beside(
    store: &Store,
    group: ContactGroupId,
    words: &str,
    order: ContactOrder,
) -> Result<(Vec<ContactRow>, bool), StoreError> {
    let Some(open) = store.open_contact_group(group).await? else {
        return Ok((Vec::new(), false));
    };
    let account = open.group.account;
    let most = MOST_FOUND as usize;
    let mut people = Vec::new();
    let mut from = 0;
    loop {
        let (rows, is_all) = if words.trim().is_empty() {
            let of = ContactsOf::Account(account);
            let rows = store.contact_list(of, order, from, MOST_ROWS).await?;
            let is_all = rows.len() < MOST_ROWS as usize;
            (rows, is_all)
        } else {
            (
                store.find_contacts(words.to_owned(), MOST_ROWS).await?,
                true,
            )
        };
        from += MOST_ROWS;
        let all = rows.iter().map(|row| row.contact).collect();
        for (row, parts) in rows.into_iter().zip(store.contacts_stand(all).await?) {
            let there = parts.iter().any(|part| part.account == account);
            let is_in = parts.iter().any(|part| part.groups.contains(&group));
            if there && !is_in {
                people.push(row);
            }
        }
        if is_all || people.len() > most {
            break;
        }
    }
    let is_cut = people.len() > most;
    people.truncate(most);
    Ok((people, is_cut))
}

/// Whether the people of a group may be changed: in its address book, or in the account's main one.
pub(super) fn can_change(accounts: &Accounts, group: &OpenGroup) -> bool {
    let Some(known) = accounts.get(group.group.account) else {
        return false;
    };
    let has_groups = known
        .can
        .is_some_and(|can| can.groups != ContactGroups::None);
    let mut books = known.places.iter();
    let is_open = match &group.place {
        Some(place) => books.any(|book| book.remote == *place && book.place.rights.change),
        None => books.any(|book| book.place.rights.change),
    };
    has_groups && is_open
}

/// The small card of whoever has this address.
pub(super) async fn card(
    store: &Store,
    accounts: &Accounts,
    (address, name, account): (&str, &str, Option<AccountId>),
    now: Timestamp,
) -> Result<PersonCard, StoreError> {
    let found = store.contacts_with(vec![address.to_owned()]).await?;
    let row = found.into_iter().next().flatten();
    let mut shown = PersonCard {
        address: address.to_owned(),
        name: name.to_owned(),
        known: None,
        first_mail: None,
        next: None,
        adds_to: accounts
            .open_books(account)
            .first()
            .map(|(book, _)| book.place.account),
    };
    let mut addresses = vec![address.to_owned()];
    if let Some(row) = row {
        let parts = store.open_person(row.contact).await?;
        let card = together(accounts, &parts);
        addresses.extend(card.emails.iter().map(|email| email.address.clone()));
        shown.name = row.name;
        shown.known = Some(KnownCard {
            contact: row.contact,
            job: row.job,
            company: row.company,
            phones: card.phones,
            star: star(accounts, &parts),
        });
    }
    let lately = store.lately_with(addresses, now, 1).await?;
    shown.first_mail = lately.first_mail;
    shown.next = lately.next;
    Ok(shown)
}

/// What a change of contacts that stopped says to the user; `None` for one that goes on, or is about something else.
pub(super) async fn stopped(
    store: &Store,
    item: &WaitingItem,
) -> Result<Option<Stopped>, StoreError> {
    let ItemCall::Contact(call) = &item.call else {
        return Ok(None);
    };
    if !matches!(item.state, ItemState::Question | ItemState::Failed) {
        return Ok(None);
    }
    let mut card = None;
    let what = match &call.work {
        ContactWork::Create { .. } => Wanted::Add,
        ContactWork::Change { .. } => Wanted::Save,
        ContactWork::Delete { .. } => Wanted::Delete,
        ContactWork::Favourite { .. } => Wanted::Star,
        ContactWork::CreateGroup { .. } => Wanted::AddGroup,
        ContactWork::RenameGroup { .. } => Wanted::RenameGroup,
        ContactWork::DeleteGroup { .. } => Wanted::DeleteGroup,
        ContactWork::ChangeMembers { .. } => Wanted::Members,
    };
    let name = match (&call.work, item.contact, item.group) {
        (ContactWork::CreateGroup { name, .. }, ..) => name.clone(),
        (ContactWork::RenameGroup { from, .. }, ..) => from.clone(),
        (ContactWork::Create { card, .. }, ..) => card.shown_name(),
        (_, Some(contact), _) => {
            card = store
                .contact_at_server(contact)
                .await?
                .map(|record| record.card);
            let row = store.contact_row(contact).await?.map(|row| row.name);
            // Whoever is shown as deleted has no row.
            row.or(card.as_ref().map(ContactCard::shown_name))
                .unwrap_or_default()
        }
        (_, None, Some(group)) => {
            let groups = store.contact_groups().await?;
            let group = groups.into_iter().find(|one| one.id == group);
            group.map(|group| group.name).unwrap_or_default()
        }
        _ => String::new(),
    };
    let problem = item.problem.clone().unwrap_or_default();
    let why = if let Some(fields) = fields_changed_elsewhere(&problem) {
        let wanted = match (&call.work, &card) {
            (ContactWork::Change { wish, .. }, Some(card)) => Some(Box::new(card.with(wish))),
            _ => None,
        };
        Why::ChangedElsewhere {
            fields,
            now: card.map(Box::new),
            wanted,
        }
    } else if problem == FATE_UNKNOWN {
        Why::MayBeDone
    } else if problem == PLACE_GONE {
        Why::PlaceGone
    } else if problem.starts_with(QUOTA) {
        Why::NoRoom
    } else {
        Why::Failed { details: problem }
    };
    Ok(Some(Stopped {
        change: item.id,
        account: item.account,
        contact: item.contact,
        group: item.group,
        name,
        what,
        why,
    }))
}

/// What the engine writes before the words of an error that says so: the name of [`ErrorKind::QuotaExceeded`](my_mail_provider::ErrorKind::QuotaExceeded).
const QUOTA: &str = "QuotaExceeded:";

/// Contacts of one account that may be the same person.
pub(super) async fn twins(store: &Store, accounts: &Accounts) -> Result<Vec<Twin>, StoreError> {
    let mut all = Vec::new();
    for known in &accounts.0 {
        let Some(can) = known.can.filter(|_| known.is_shown) else {
            continue;
        };
        for twins in store.contact_twins(known.account).await? {
            if all.len() == MOST_TWINS {
                return Ok(all);
            }
            let (Some(one), Some(other)) = (
                part(store, twins.one).await?,
                part(store, twins.other).await?,
            ) else {
                continue;
            };
            let is_open = |part: &OpenContact, is_one: bool| {
                let rights = accounts.book(part.place).map(|book| book.place.rights);
                rights.is_some_and(|rights| if is_one { rights.change } else { rights.delete })
            };
            if !is_open(&one, true) || !is_open(&other, false) {
                // Nothing could be done about them.
                continue;
            }
            let union = united(&own(&one, can), &other.record.card);
            let more = other.kept.as_ref();
            all.push(Twin {
                account: known.account,
                same: twins.same,
                together: union.card,
                lost: union.lost,
                holds_more: (!other.record.more.is_empty())
                    .then_some(true)
                    .or_else(|| more.and_then(my_mail_provider::contacts::holds_more)),
                one: (one.id, one.record.card),
                other: (other.id, other.record.card),
            });
        }
    }
    Ok(all)
}

/// One contact, whoever it is one person with.
pub(super) async fn part(
    store: &Store,
    contact: ContactId,
) -> Result<Option<OpenContact>, StoreError> {
    let parts = store.open_person(contact).await?;
    Ok(parts.into_iter().find(|part| part.id == contact))
}

/// Whether what is `locked` can't be said of whom a form is about.
pub(super) fn locked(own: &[Own]) -> Vec<ContactField> {
    let mut all: Vec<ContactField> = own.iter().flat_map(|own| own.locked.clone()).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// The groups of these accounts, and whether these contacts are in them.
pub(super) async fn groups(
    store: &Store,
    accounts: &[AccountId],
    of: &[ContactGroupId],
) -> Result<Vec<(ShownGroup, bool)>, StoreError> {
    let mut groups = store.contact_groups().await?;
    groups.retain(|group| accounts.contains(&group.account));
    let is_in = |group: &ShownGroup| of.contains(&group.id);
    Ok(groups
        .into_iter()
        .map(|group| (group.clone(), is_in(&group)))
        .collect())
}

#[cfg(test)]
mod tests {
    use my_mail_model::ClaimedAddress;

    use super::*;

    #[test]
    fn somebody_is_known_however_the_address_is_written() {
        let known = [KnownPerson {
            name: "Lena Fischer".into(),
            address: ClaimedAddress::new("lena@m\u{fc}nchen.example"),
            written: 1,
            received: 0,
            last: Timestamp::from_unix_millis(0),
        }];
        let name = |address: &str| among(&known, address).name;
        assert_eq!(name("Lena@xn--mnchen-3ya.example"), "Lena Fischer");
        assert_eq!(name("lena@munchen.example"), "");
        let nobody = among(&known, "lena@munchen.example");
        assert_eq!(nobody.address, "lena@munchen.example");
    }
}
