//! The contacts at a `CardDAV` server, whose contacts are cards in files, and every change writes the whole of one.
//!
//! - The id of a contact is the address of its file. Groups know it by another name, its `UID`.
//! - A group is a card with members (Apple's servers and programs), or a name on each contact (`CATEGORIES`, as Nextcloud has
//!   it). A server can hold both, and both are shown and changed as what they are.
//! - The client says that a card was changed elsewhere for any difference. Whether that is in the way is looked at here, field by
//!   field, as with the others.
//! - Which contact is a favourite nobody has agreed on how to write.

use my_mail_dav::{
    Collection, DavError, Deleted, Homes, Href, Item, Outcome, Telling, is_same, name_for,
};
use my_mail_ical::{CardDate, CardVersion, Contact, Member as CardMember, Property};
use my_mail_model::{
    ContactAbilities, ContactCall, ContactCard, ContactDay, ContactField, ContactGroups,
    ContactMore, ContactNews, ContactOutcome, ContactPlaceRecord, ContactRecord, ContactRights,
    ContactSaved, ContactWish, ContactWork, GroupKey, GroupMember, GroupRecord, Member, NewItemKey,
    RemoteId, Seen, StoredContact, Timestamp,
};
use serde::{Deserialize, Serialize};

use super::error::{ContactError, ContactRefusal};
use super::files::{Place, Server, is_made_from, keep, read_kept};
use super::{
    ContactRound, Cursor, LOOKS, PlaceList, aside, check_change, done, in_the_way, is_as_wished,
    is_called, more, remote_id, words,
};

pub(super) const ABILITIES: ContactAbilities = ContactAbilities {
    groups: ContactGroups::Either,
    favourites: false,
    directory: false,
    kinds_of_email: true,
    birthday_without_year: true,
    limits: None,
};

/// The contacts at a server.
#[derive(Debug, Clone)]
pub struct CardDav {
    pub(super) server: Server,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Marked {
    Dav(Place),
}

type Card = Item<Contact>;

pub(super) fn card(said: &Contact) -> ContactCard {
    let (company, department) = said.company();
    let birthday = said.birthday().map(|date| match date {
        CardDate::Day(day) => words::day(
            day,
            said.component()
                .property("BDAY")
                .map_or("", Property::value),
        ),
        CardDate::Words(text) => match words::line(&text) {
            text if text.is_empty() => ContactDay::Unsaid,
            text => ContactDay::Words(text),
        },
    });
    ContactCard {
        name: words::name(&said.name(), &said.full_name(), &company),
        nickname: words::line(&said.nickname()),
        company: words::line(&company),
        department: words::line(&department),
        job_title: words::line(&said.title()),
        emails: words::emails(&said.emails()),
        phones: words::phones(&said.phones()),
        addresses: words::addresses(&said.addresses()),
        pages: words::pages(&said.pages()),
        chats: words::chats(&said.chats()),
        birthday: birthday.unwrap_or_default(),
        notes: words::clean(&said.note()),
    }
}

pub(super) fn say(card: &mut Contact, wish: &ContactWish) -> Result<(), ContactRefusal> {
    if let Some(name) = &wish.name {
        card.set_name(&words::to_name(name));
    }
    if let Some(name) = &wish.nickname {
        card.set_nickname(&words::line(name));
    }
    if wish.company.is_some() || wish.department.is_some() {
        let before = card.company();
        let said = |wished: &Option<String>| wished.as_deref().map(words::line);
        let company = said(&wish.company).unwrap_or_else(|| before.0.clone());
        let department = said(&wish.department).unwrap_or_else(|| before.1.clone());
        if card.full_name() == before.0 {
            card.set_full_name(&company);
        }
        card.set_company(&company, &department);
    }
    if let Some(job) = &wish.job_title {
        card.set_title(&words::line(job));
    }
    if let Some(emails) = &wish.emails {
        card.set_emails(&words::to_emails(emails));
    }
    if let Some(phones) = &wish.phones {
        card.set_phones(&words::to_phones(phones));
    }
    if let Some(addresses) = &wish.addresses {
        card.set_addresses(&words::to_addresses(addresses));
    }
    if let Some(pages) = &wish.pages {
        card.set_pages(&words::to_pages(pages));
    }
    if let Some(chats) = &wish.chats {
        card.set_chats(&words::to_chats(chats));
    }
    if let Some(notes) = &wish.notes {
        card.set_note(&words::clean(notes));
    }
    let day = match &wish.birthday {
        None => return Ok(()),
        Some(ContactDay::Unsaid) => None,
        Some(ContactDay::Day(day)) => {
            let unsupported = ContactRefusal::Unsupported(ContactField::Birthday);
            Some(CardDate::Day(words::to_day(*day).ok_or(unsupported)?))
        }
        Some(ContactDay::Words(text)) => Some(CardDate::Words(words::line(text))),
    };
    card.set_birthday(day.as_ref());
    Ok(())
}

/// What a card says a second time.
pub(super) fn others(said: &Contact) -> Vec<ContactMore> {
    use ContactField as Ours;
    let companies = said.other_companies().into_iter();
    let companies = companies.map(|(company, department)| match (company, department) {
        (company, department) if department.is_empty() => company,
        (company, department) if company.is_empty() => department,
        (company, department) => format!("{company}, {department}"),
    });
    let all = [
        (Ours::Name, said.other_full_names()),
        (Ours::Nickname, said.other_nicknames()),
        (Ours::Company, companies.collect()),
        (Ours::JobTitle, said.other_titles()),
        (Ours::Notes, said.other_notes()),
    ];
    let all = all.iter();
    all.flat_map(|(field, texts)| texts.iter().filter_map(|text| more(*field, text)))
        .collect()
}

fn in_part(item: &Card) -> Vec<ContactField> {
    if item.is_whole() {
        Vec::new()
    } else {
        ContactField::ALL.to_vec()
    }
}

/// The properties that say a field.
const fn names_of(field: ContactField) -> &'static [&'static str] {
    use ContactField as Ours;
    match field {
        Ours::Name => &["N", "FN", "SORT-STRING"],
        Ours::Nickname => &["NICKNAME"],
        Ours::Company | Ours::Department => &["ORG"],
        Ours::JobTitle => &["TITLE"],
        Ours::Emails => &["EMAIL"],
        Ours::Phones => &["TEL"],
        Ours::Addresses => &["ADR"],
        Ours::Pages => &["URL"],
        Ours::Chats => &["IMPP"],
        Ours::Birthday => &["BDAY"],
        Ours::Notes => &["NOTE"],
    }
}

/// The card as the user saw it, with what they wrote themselves since.
fn read_seen(seen: &Seen<ContactField>, id: &RemoteId) -> Result<Card, ContactRefusal> {
    let mut item = read_kept::<Contact>(&seen.first, id)?;
    for own in &seen.own {
        let answer = read_kept::<Contact>(&own.answer, id)?;
        if is_made_from(&own.answer, &item) {
            // Many servers write a card anew in their own way.
            item = answer;
            continue;
        }
        let (before, now) = (card(&item.file), card(&answer.file));
        let mut names: Vec<_> = super::told_apart(
            &own.fields,
            &[ContactField::Company, ContactField::Department],
            &before,
            &now,
        )
        .flat_map(names_of)
        .copied()
        .collect();
        // A company without a name is shown by its own.
        if names.contains(&"ORG")
            && item.file.full_name() == before.company
            && answer.file.full_name() == now.company
        {
            names.push("FN");
        }
        // The time stamp of a change is that of who wrote it last, and tells a later one of the user's own apart from this one.
        names.push("REV");
        item.file.take_over(&names, &answer.file);
    }
    Ok(item)
}

/// What a file says: a contact or a group. `None` when it cannot be stored.
fn news(item: &Card) -> Option<ContactNews> {
    news_made(item, None)
}

/// The same of one that a change of ours alone made from this version.
fn news_made(item: &Card, made_from: Option<&str>) -> Option<ContactNews> {
    let id = remote_id(item.href.as_str())?;
    let shown_name = words::line(&item.file.display_name());
    if item.file.is_group() {
        let members = item.file.members().into_iter().map(|member| match member {
            CardMember::Card(uid) => GroupMember::Contact(uid),
            CardMember::Mailbox(address) => GroupMember::Address(words::line(&address)),
            CardMember::Other(_) => GroupMember::Unknown,
        });
        return Some(ContactNews::Group(Box::new(GroupRecord {
            id,
            name: shown_name,
            members: Some(members.collect()),
        })));
    }
    let groups = item.file.categories().into_iter();
    let groups = groups.map(|name| words::line(&name));
    Some(ContactNews::Contact(Box::new(StoredContact {
        contact: ContactRecord {
            id,
            uid: Some(item.uid()).filter(|uid| !uid.is_empty()),
            shown_name,
            card: card(&item.file),
            groups: groups
                .filter(|name| !name.is_empty())
                .map(GroupKey::Name)
                .collect(),
            is_favourite: false,
            in_part: in_part(item),
            more: others(&item.file),
            written_at: None,
        },
        kept: keep(item, made_from)?,
    })))
}

/// The same outcome for a contact that was found under another id than the one it was asked about.
fn renamed(mut outcome: ContactOutcome, from: &RemoteId, to: RemoteId) -> ContactOutcome {
    if let ContactOutcome::Done(ContactSaved { news, .. })
    | ContactOutcome::ChangedElsewhere { news, .. } = &mut outcome
    {
        let from = from.clone();
        news.insert(0, ContactNews::Renamed { from, to });
    }
    outcome
}

fn all_news(item: &Card) -> Vec<ContactNews> {
    news(item).into_iter().collect()
}

fn moment(at: Timestamp) -> jiff::Timestamp {
    jiff::Timestamp::from_millisecond(at.unix_millis()).unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

/// An empty card in the form the address book takes; the older one where it takes both, as every program reads that.
fn new_card(key: &NewItemKey, at: &Collection) -> Contact {
    let version = if at.card_versions.v4 && !at.card_versions.v3 {
        CardVersion::V4
    } else {
        CardVersion::V3
    };
    let mut card = Contact::new(&key.id(), version);
    card.touch(moment(key.at()));
    card
}

fn uids(members: &[Member]) -> Result<Vec<CardMember>, ContactRefusal> {
    let uid = |one: &Member| one.uid.clone().map(CardMember::Card);
    let unnamed = ContactRefusal::Invalid("a contact no group can name");
    let uids = members.iter().map(|one| uid(one).ok_or(unnamed));
    uids.collect()
}

/// Whether these are in a group, and those are not.
fn is_regrouped(group: &Contact, join: &[CardMember], leave: &[CardMember]) -> bool {
    let members = group.members();
    join.iter().all(|member| members.contains(member))
        && !leave.iter().any(|member| members.contains(member))
}

/// What a call does to the names of the groups somebody is in.
type Regroup<'a> = dyn Fn(&mut Vec<String>) + Send + Sync + 'a;

fn join_in(groups: &mut Vec<String>, name: &str) {
    if !groups.iter().any(|group| is_called(group, name)) {
        groups.push(name.to_owned());
    }
}

fn leave_it(groups: &mut Vec<String>, name: &str) {
    groups.retain(|group| !is_called(group, name));
}

/// Somebody who left it meanwhile does not join it by its new name.
fn rename_in(groups: &mut Vec<String>, from: &str, to: &str) {
    if groups.iter().any(|group| is_called(group, from)) {
        for group in groups.iter_mut().filter(|group| is_called(group, from)) {
            to.clone_into(group);
        }
        let mut is_there = false;
        groups.retain(|group| !is_called(group, to) || !std::mem::replace(&mut is_there, true));
    }
}

/// Where and when a call is made.
struct At<'a> {
    homes: &'a Homes,
    place: &'a RemoteId,
    /// The time the card says it was changed.
    now: jiff::Timestamp,
}

/// What came of changing a file, whatever anybody else changed in it.
enum Edited {
    Done(Box<Card>),
    Gone,
}

impl CardDav {
    pub(super) fn new(client: my_mail_dav::Dav) -> Self {
        Self {
            server: Server::new(client),
        }
    }

    pub(super) async fn places(&self, known: &[RemoteId]) -> Result<PlaceList, ContactError> {
        let known = known.iter().filter_map(|id| id.as_str().parse().ok());
        let known: Vec<Href> = known.collect();
        let found = self.server.list(&known).await?;
        let places = found.list.iter().filter_map(|one| {
            Some(ContactPlaceRecord {
                id: remote_id(one.href.as_str())?,
                name: one.name.clone(),
                is_main: false,
                rights: ContactRights {
                    add: one.rights.add,
                    change: one.rights.change,
                    delete: one.rights.delete,
                },
            })
        });
        let mut places: Vec<_> = places.collect();
        // A server has no word for the main one: it is the first that takes new contacts.
        if let Some(main) = places.iter_mut().find(|place| place.rights.add) {
            main.is_main = true;
        }
        Ok(PlaceList {
            unreadable: found.doubtful + found.list.len() - places.len(),
            places,
        })
    }

    pub(super) async fn round(
        &self,
        id: &RemoteId,
        cursor: Option<&Cursor>,
    ) -> Result<ContactRound, ContactError> {
        let place = cursor.and_then(Cursor::read);
        let begins = place.is_none();
        let mut place = place.map_or_else(Place::start, |Marked::Dav(place)| place);
        let portion = self.server.round(id, &mut place).await?;
        let items = portion.items;
        let count = items.len();
        let read = aside(move || items.iter().filter_map(news).collect::<Vec<_>>()).await?;
        let unread = count - read.len();
        let mut news: Vec<_> = portion.gone.into_iter().map(ContactNews::Removed).collect();
        news.extend(read);
        news.extend(portion.unreadable.into_iter().map(ContactNews::Unreadable));
        Ok(ContactRound {
            news,
            cursor: Cursor::write(&Marked::Dav(place))?,
            is_full: portion.is_full,
            begins,
            unnamed: portion.unnamed + unread,
            has_more: portion.has_more,
            stuck: portion.stuck,
        })
    }

    pub(super) async fn contact(
        &self,
        place: &RemoteId,
        id: &RemoteId,
    ) -> Result<ContactNews, ContactError> {
        let book = self.server.collection(place, false).await?;
        let Some(item) = self.server.file(&book, id).await? else {
            return Ok(ContactNews::Removed(id.clone()));
        };
        news(&item).ok_or_else(|| ContactRefusal::Invalid("a contact that cannot be stored").into())
    }

    pub(super) async fn write(
        &self,
        call: &ContactCall,
        from: Option<&Seen<ContactField>>,
    ) -> Result<ContactOutcome, ContactError> {
        let homes = self.server.homes().await?;
        let at = At {
            homes: &homes,
            place: &call.place,
            now: moment(call.at),
        };
        let kept = |id| read_seen(from.ok_or(ContactRefusal::Kept)?, id);
        match &call.work {
            ContactWork::Create { key, card, groups } => self.create(&at, key, card, groups).await,
            ContactWork::Change { id, wish } => {
                let seen = kept(id)?;
                let outcome = self.change(&at, seen.clone(), wish).await?;
                if outcome != ContactOutcome::Gone {
                    return Ok(outcome);
                }
                let Some((seen, to)) = self.moved(at.place, seen).await? else {
                    return Ok(outcome);
                };
                Ok(renamed(self.change(&at, seen, wish).await?, id, to))
            }
            ContactWork::Delete { id } => {
                let seen = kept(id)?;
                let book = self.server.collection(at.place, false).await?;
                let there = self.server.file::<Contact>(&book, id).await?;
                if there.is_none()
                    && let Some((seen, to)) = self.moved(at.place, seen.clone()).await?
                {
                    return Ok(renamed(self.delete(&at, &seen, &to).await?, id, to));
                }
                self.delete(&at, &seen, id).await
            }
            ContactWork::Favourite { .. } => Err(ContactRefusal::NoSuchThing("favourites").into()),
            ContactWork::CreateGroup { key, name, members } => {
                self.create_group(&at, key, &words::line(name), &uids(members)?)
                    .await
            }
            ContactWork::RenameGroup {
                group: GroupKey::Item(id),
                from,
                to,
                ..
            } => self.rename(&at, id, from, &words::line(to)).await,
            ContactWork::RenameGroup {
                group: GroupKey::Name(name),
                to,
                members,
                ..
            } => {
                let to = words::line(to);
                let rename = |groups: &mut Vec<String>| rename_in(groups, name, &to);
                self.regroup(&at, &[(members, &rename)]).await
            }
            ContactWork::DeleteGroup {
                group: GroupKey::Item(id),
                ..
            } => self.delete_group(&at, id).await,
            ContactWork::DeleteGroup {
                group: GroupKey::Name(name),
                members,
            } => {
                let leave = |groups: &mut Vec<String>| leave_it(groups, name);
                self.regroup(&at, &[(members, &leave)]).await
            }
            ContactWork::ChangeMembers {
                group: GroupKey::Item(id),
                join,
                leave,
            } => {
                let (join, leave) = (uids(join)?, uids(leave)?);
                Ok(match self.regroup_card(&at, id, &join, &leave).await? {
                    Edited::Done(item) => {
                        let is_as_wished = is_regrouped(&item.file, &join, &leave);
                        done(all_news(&item), is_as_wished)
                    }
                    Edited::Gone => ContactOutcome::Gone,
                })
            }
            ContactWork::ChangeMembers {
                group: GroupKey::Name(name),
                join,
                leave,
            } => {
                let joins = |groups: &mut Vec<String>| join_in(groups, name);
                let leaves = |groups: &mut Vec<String>| leave_it(groups, name);
                self.regroup(&at, &[(join, &joins), (leave, &leaves)]).await
            }
        }
    }

    /// Makes a file under a key. One that is there under it already is ours, whatever became of it since.
    async fn make(
        &self,
        at: &At<'_>,
        book: &Collection,
        key: &NewItemKey,
        file: &Contact,
    ) -> Result<Option<Card>, ContactError> {
        let name = name_for::<Contact>(&key.id());
        let client = &self.server.client;
        let made = client.create(at.homes, book, &name, file, Telling::Nobody);
        Ok(match made.await? {
            Outcome::Saved(saved) => Some(saved.item),
            Outcome::ChangedElsewhere(now) => Some(*now),
            Outcome::Gone => None,
        })
    }

    async fn create(
        &self,
        at: &At<'_>,
        key: &NewItemKey,
        wished: &ContactCard,
        groups: &[GroupKey],
    ) -> Result<ContactOutcome, ContactError> {
        let book = self.server.collection(at.place, false).await?;
        let mut new = new_card(key, &book);
        let wish = ContactWish::all_of(wished);
        say(&mut new, &wish)?;
        let names = groups.iter().filter_map(|group| match group {
            GroupKey::Name(name) => Some(name.as_str()),
            GroupKey::Item(_) => None,
        });
        new.set_categories(&names.collect::<Vec<_>>());
        let Some(item) = self.make(at, &book, key, &new).await? else {
            return Ok(ContactOutcome::Gone);
        };
        let mut news = all_news(&item);
        let there = item.file.categories();
        let is_in = |name: &String| there.iter().any(|group| is_called(group, name));
        let mut is_as_wished = is_as_wished(&card(&item.file), &card(&new), &wish)
            && new.categories().iter().all(is_in);
        let member = [CardMember::Card(item.uid())];
        for group in groups {
            let GroupKey::Item(id) = group else {
                continue;
            };
            match self.regroup_card(at, id, &member, &[]).await? {
                Edited::Done(group) => {
                    is_as_wished &= is_regrouped(&group.file, &member, &[]);
                    news.extend(all_news(&group));
                }
                // It was deleted meanwhile, and the contact is wanted all the same.
                Edited::Gone => is_as_wished = false,
            }
        }
        Ok(done(news, is_as_wished))
    }

    async fn change(
        &self,
        at: &At<'_>,
        mut item: Card,
        wish: &ContactWish,
    ) -> Result<ContactOutcome, ContactError> {
        let seen = card(&item.file);
        check_change(&seen, &in_part(&item), wish)?;
        let mut left = wish.clone();
        let book = self.server.collection(at.place, false).await?;
        for _ in 0..LOOKS {
            let mut file = item.file.clone();
            say(&mut file, &left.beyond(&card(&item.file)))?;
            let goal = card(&file);
            if file == item.file {
                // An earlier try of this call can have done it.
                return Ok(done(all_news(&item), is_as_wished(&goal, &goal, wish)));
            }
            file.touch(at.now);
            let client = &self.server.client;
            let changed = client.change(at.homes, &book, &item, &file, Telling::Nobody);
            let now = match changed.await? {
                Outcome::Gone => return Ok(ContactOutcome::Gone),
                Outcome::Saved(saved) => {
                    let now = card(&saved.item.file);
                    let is_as_wished = is_as_wished(&now, &goal, wish);
                    let made_from = item.version().filter(|_| saved.is_only_ours);
                    let news = news_made(&saved.item, made_from);
                    return Ok(done(news.into_iter().collect(), is_as_wished));
                }
                Outcome::ChangedElsewhere(now) => *now,
            };
            // What is as it was to be, by an earlier try or by somebody else, is not done once more: a note that was cleared
            // can have another behind it.
            let there = card(&now.file);
            let different = there.differences(&goal);
            let reached = left.fields().into_iter();
            let reached: Vec<_> = reached.filter(|field| !different.contains(field)).collect();
            left = left.without(&reached);
            let fields = in_the_way(&left, &seen, &there, &in_part(&now));
            if !fields.is_empty() {
                return Ok(ContactOutcome::ChangedElsewhere {
                    news: all_news(&now),
                    fields,
                });
            }
            item = now;
        }
        // Somebody changes it all the time.
        Ok(ContactOutcome::ChangedElsewhere {
            news: all_news(&item),
            fields: wish.fields(),
        })
    }

    /// A card that isn't at its address may only have got another one: it is found by its `UID`, which no other card of an address book has.
    /// As it was seen, at the address where it is now. A server that knows no such question has nothing to say.
    async fn moved(
        &self,
        place: &RemoteId,
        seen: Card,
    ) -> Result<Option<(Card, RemoteId)>, ContactError> {
        let Some(there) = self.with_uid(place, &seen.uid()).await? else {
            return Ok(None);
        };
        let to = remote_id(there.href.as_str()).filter(|_| there.href != seen.href);
        Ok(to.map(|to| (seen.at(there.href), to)))
    }

    async fn with_uid(&self, place: &RemoteId, uid: &str) -> Result<Option<Card>, ContactError> {
        let book = self.server.collection(place, false).await?;
        match self.server.client.card_with_uid(&book, uid).await {
            Ok(found) => Ok(found),
            Err(DavError::Unsupported | DavError::BadAnswer(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn delete(
        &self,
        at: &At<'_>,
        seen: &Card,
        id: &RemoteId,
    ) -> Result<ContactOutcome, ContactError> {
        let client = &self.server.client;
        let mut item = seen.clone();
        for _ in 0..LOOKS {
            let now = match client.delete(at.homes, &item, Telling::Nobody).await? {
                Deleted::Done(_) => return Ok(done(vec![ContactNews::Removed(id.clone())], true)),
                Deleted::ChangedElsewhere(now) => *now,
            };
            // Which groups it is in says nothing about whether it is wanted.
            let mut without = now.file.clone();
            let groups = seen.file.categories();
            without.set_categories(&groups.iter().map(String::as_str).collect::<Vec<_>>());
            if !is_same(&without, &seen.file) {
                return Ok(ContactOutcome::ChangedElsewhere {
                    fields: card(&seen.file).differences(&card(&now.file)),
                    news: all_news(&now),
                });
            }
            item = now;
        }
        // Somebody puts it into other groups all the time.
        Ok(ContactOutcome::ChangedElsewhere {
            fields: Vec::new(),
            news: all_news(&item),
        })
    }

    /// Changes a file as it is now, again when somebody was faster.
    async fn edit(
        &self,
        at: &At<'_>,
        place: &RemoteId,
        id: &RemoteId,
        change: impl Fn(&mut Contact),
    ) -> Result<Edited, ContactError> {
        let book = self.server.collection(place, false).await?;
        let Some(mut item) = self.server.file::<Contact>(&book, id).await? else {
            return Ok(Edited::Gone);
        };
        for _ in 0..LOOKS {
            let mut file = item.file.clone();
            change(&mut file);
            if file == item.file {
                return Ok(Edited::Done(Box::new(item)));
            }
            file.touch(at.now);
            let client = &self.server.client;
            let changed = client.change(at.homes, &book, &item, &file, Telling::Nobody);
            match changed.await? {
                Outcome::Saved(saved) => return Ok(Edited::Done(Box::new(saved.item))),
                Outcome::ChangedElsewhere(now) => item = *now,
                Outcome::Gone => return Ok(Edited::Gone),
            }
        }
        // Somebody changes it all the time: later.
        Err(DavError::Busy { retry_after: None }.into())
    }

    async fn create_group(
        &self,
        at: &At<'_>,
        key: &NewItemKey,
        name: &str,
        members: &[CardMember],
    ) -> Result<ContactOutcome, ContactError> {
        let book = self.server.collection(at.place, false).await?;
        let mut group = new_card(key, &book);
        group.make_group();
        group.set_full_name(name);
        group.set_members(members);
        let made = self.make(at, &book, key, &group).await?;
        Ok(made.map_or(ContactOutcome::Gone, |item| {
            // Somebody can have changed it after a first try whose answer was lost.
            let there = item.file.members();
            let is_as_wished = words::line(&item.file.display_name()) == name
                && members.iter().all(|member| there.contains(member));
            done(all_news(&item), is_as_wished)
        }))
    }

    async fn regroup_card(
        &self,
        at: &At<'_>,
        id: &RemoteId,
        join: &[CardMember],
        leave: &[CardMember],
    ) -> Result<Edited, ContactError> {
        let change = |group: &mut Contact| {
            let before = group.members();
            let mut members = before.clone();
            members.retain(|member| !leave.contains(member));
            for member in join {
                if !members.contains(member) {
                    members.push(member.clone());
                }
            }
            if members != before {
                group.set_members(&members);
            }
        };
        self.edit(at, at.place, id, change).await
    }

    async fn rename(
        &self,
        at: &At<'_>,
        id: &RemoteId,
        from: &str,
        to: &str,
    ) -> Result<ContactOutcome, ContactError> {
        let from = words::line(from);
        let change = |group: &mut Contact| {
            if words::line(&group.display_name()) == from {
                group.set_full_name(to);
            }
        };
        let Edited::Done(item) = self.edit(at, at.place, id, change).await? else {
            return Ok(ContactOutcome::Gone);
        };
        let news = all_news(&item);
        if words::line(&item.file.display_name()) == to {
            return Ok(done(news, true));
        }
        Ok(ContactOutcome::ChangedElsewhere {
            news,
            fields: Vec::new(),
        })
    }

    /// Deletes the card of a group as it is now: who joined it meanwhile stays as well.
    async fn delete_group(
        &self,
        at: &At<'_>,
        id: &RemoteId,
    ) -> Result<ContactOutcome, ContactError> {
        let book = self.server.collection(at.place, false).await?;
        let mut there = self.server.file::<Contact>(&book, id).await?;
        for _ in 0..LOOKS {
            let Some(item) = there else {
                return Ok(done(vec![ContactNews::Removed(id.clone())], true));
            };
            if !item.file.is_group() {
                return Err(ContactRefusal::Invalid("a contact that is no group").into());
            }
            let client = &self.server.client;
            there = match client.delete(at.homes, &item, Telling::Nobody).await? {
                Deleted::Done(_) => None,
                Deleted::ChangedElsewhere(now) => Some(*now),
            };
        }
        match there {
            None => Ok(done(vec![ContactNews::Removed(id.clone())], true)),
            Some(_) => Err(DavError::Busy { retry_after: None }.into()),
        }
    }

    /// Changes the names of groups on people, one after the other. What was done stays done when a later one fails, and the
    /// same call goes on where it stopped.
    async fn regroup(
        &self,
        at: &At<'_>,
        work: &[(&Vec<Member>, &Regroup<'_>)],
    ) -> Result<ContactOutcome, ContactError> {
        let mut saved = ContactSaved {
            news: Vec::new(),
            is_as_wished: true,
            missing: Vec::new(),
        };
        for (members, change) in work {
            for member in *members {
                let edit = |card: &mut Contact| {
                    let before = card.categories();
                    let mut groups = before.clone();
                    change(&mut groups);
                    if groups != before {
                        let names: Vec<&str> = groups.iter().map(String::as_str).collect();
                        card.set_categories(&names);
                    }
                };
                let mut edited = self.edit(at, &member.place, &member.id, edit).await?;
                if let (Edited::Gone, Some(uid)) = (&edited, &member.uid)
                    && let Some(there) = self.with_uid(&member.place, uid).await?
                    && let Some(to) = remote_id(there.href.as_str())
                {
                    edited = self.edit(at, &member.place, &to, edit).await?;
                    if to != member.id {
                        let from = member.id.clone();
                        saved.news.push(ContactNews::Renamed { from, to });
                    }
                }
                match edited {
                    Edited::Done(item) => {
                        let there = item.file.categories();
                        let mut goal = there.clone();
                        change(&mut goal);
                        saved.is_as_wished &= goal == there;
                        saved.news.extend(all_news(&item));
                    }
                    Edited::Gone => saved.missing.push(member.id.clone()),
                }
            }
        }
        saved.is_as_wished &= saved.missing.is_empty();
        Ok(ContactOutcome::Done(saved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_renamed_group_is_joined_by_nobody_and_stands_once() {
        for (groups, after) in [("a b", "c b"), ("b", "b"), ("c a", "c"), ("a c", "c")] {
            let mut groups: Vec<String> = groups.split(' ').map(str::to_owned).collect();
            rename_in(&mut groups, "a", "c");
            assert_eq!(groups.join(" "), after);
        }
    }

    #[test]
    fn a_wish_that_changes_nothing_leaves_a_card_as_it_is() {
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:Fischer;Lena;;;\r\nFN:Lena (work)\r\n\
                    ORG:Example;A;B\r\nBDAY:1984-02\r\nX-SPOUSE:Tom\r\nTEL;TYPE=CELL:+49 30\r\nEND:VCARD\r\n";
        let before = Contact::read_all(text.as_bytes()).unwrap().remove(0);
        let shown = card(&before);
        assert!(matches!(shown.birthday, ContactDay::Words(_)));
        let mut after = before.clone();
        let wish = ContactWish::all_of(&shown).beyond(&shown);
        say(&mut after, &wish).unwrap();
        assert_eq!(after, before);
        let wish = ContactWish {
            company: Some("Other".to_owned()),
            ..ContactWish::default()
        };
        say(&mut after, &wish).unwrap();
        assert_eq!(card(&after).department, shown.department);
        assert_eq!(after.full_name(), "Lena (work)");
        assert!(after.component().property("X-SPOUSE").is_some());
    }
}
