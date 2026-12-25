//! Google's contacts: one address book, groups with ids, favourites as one group more, and any number of everything.
//!
//! - Google's lists lag some minutes behind what was written. So a contact says when it was written, and one whose answer was
//!   lost is looked for until it can be said that it was not made.
//! - The version, and what was changed meanwhile, Google's client looks after itself, by Google's own fields; one of them holds
//!   several of ours (company, department and job), so a conflict is looked at once more here.

use std::time::Duration;

use my_mail_gmail::AccessTokens;
use my_mail_google::{
    ContactCard as Card, ContactChange, ContactField as Field, ContactId, ContactName,
    ContactOutcome as Outcome, ContactRecord as Record, ContactsClient, Cursor as Token,
    GoogleError, Group, GroupId, SettledContact,
};
use my_mail_model::{
    ContactAbilities, ContactCall, ContactCard, ContactDay, ContactField, ContactGroups,
    ContactLabel, ContactMore, ContactNews, ContactOutcome, ContactPhone, ContactPlaceRecord,
    ContactRecord, ContactRights, ContactSaved, ContactWish, ContactWork, DirectoryAnswer,
    GroupKey, GroupRecord, Kept, Member, NewItemKey, PersonName, RemoteId, Seen, StoredContact,
    Timestamp,
};
use serde::{Deserialize, Serialize};

use super::error::{ContactError, ContactRefusal};
use super::{
    Attempt, ContactRound, Cursor, LOOKS, PlaceList, aside, check_change, done, in_the_way,
    is_as_wished, more, remote_id, words,
};
use crate::error::ErrorKind;

/// The only address book there is, by a name of ours.
const PLACE: &str = "contacts";
/// So long a new contact can stay unseen: "writes may have a propagation delay of several minutes".
const LAG: Duration = Duration::from_mins(10);

/// What they can do.
pub(super) const fn abilities(
    can: my_mail_google::ContactAbilities,
    in_organisation: bool,
) -> ContactAbilities {
    ContactAbilities {
        groups: ContactGroups::Items,
        favourites: can.favourites,
        // Whether the permission was granted turns out when it is searched.
        directory: in_organisation,
        kinds_of_email: can.kinds_of_email,
        birthday_without_year: can.birthday_without_year,
        limits: None,
    }
}

/// The contacts of a Google account.
#[derive(Debug)]
pub struct Google<G> {
    client: ContactsClient<G>,
    can: my_mail_google::ContactAbilities,
    in_organisation: bool,
}

impl<G> Clone for Google<G> {
    fn clone(&self) -> Self {
        Self {
            client: self.client.clone(),
            can: self.can,
            in_organisation: self.in_organisation,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mark {
    Google { token: String },
}

pub(super) fn places() -> PlaceList {
    let place = remote_id(PLACE).map(|id| ContactPlaceRecord {
        id,
        name: String::new(),
        is_main: true,
        rights: ContactRights {
            add: true,
            change: true,
            delete: true,
        },
    });
    PlaceList {
        places: place.into_iter().collect(),
        unreadable: 0,
    }
}

fn contact_id(id: &RemoteId) -> Result<ContactId, ContactRefusal> {
    ContactId::new(id.as_str()).ok_or(ContactRefusal::Invalid("no contact of Google's"))
}

fn contact_ids(members: &[Member]) -> Result<Vec<ContactId>, ContactRefusal> {
    members.iter().map(|one| contact_id(&one.id)).collect()
}

fn group_id(group: &GroupKey) -> Result<GroupId, ContactRefusal> {
    match group {
        GroupKey::Item(id) => {
            GroupId::new(id.as_str()).ok_or(ContactRefusal::Invalid("no group of Google's"))
        }
        GroupKey::Name(_) => Err(ContactRefusal::NoSuchThing("groups that are names")),
    }
}

/// What Google has as one field can be several of ours.
const fn fields_of(field: Field) -> &'static [ContactField] {
    use ContactField as Ours;
    match field {
        Field::Name => &[Ours::Name],
        Field::Nickname => &[Ours::Nickname],
        Field::Work => &[Ours::Company, Ours::Department, Ours::JobTitle],
        Field::Emails => &[Ours::Emails],
        Field::Phones => &[Ours::Phones],
        Field::Addresses => &[Ours::Addresses],
        Field::Pages => &[Ours::Pages],
        Field::Chats => &[Ours::Chats],
        Field::Birthday => &[Ours::Birthday],
        Field::Notes => &[Ours::Notes],
        Field::Occasions | Field::Related | Field::Custom => &[],
    }
}

fn card(said: &Card) -> ContactCard {
    let birthday = said.birthday;
    ContactCard {
        name: words::name(&said.name, "", ""),
        nickname: said.nickname.clone(),
        company: said.company.clone(),
        department: said.department.clone(),
        job_title: said.job_title.clone(),
        emails: words::emails(&said.emails),
        phones: words::phones(&said.phones),
        addresses: words::addresses(&said.addresses),
        pages: words::pages(&said.pages),
        chats: words::chats(&said.chats),
        birthday: birthday.map_or(ContactDay::Unsaid, |day| words::day(day, "")),
        notes: said.notes.clone(),
    }
}

/// A card with what is wished.
fn say(card: &mut Card, wish: ContactWish) -> Result<(), ContactRefusal> {
    if let Some(name) = &wish.name {
        card.name = words::to_name(name);
    }
    if let Some(name) = wish.nickname {
        card.nickname = name;
    }
    if let Some(company) = wish.company {
        card.company = company;
    }
    if let Some(department) = wish.department {
        card.department = department;
    }
    if let Some(job) = wish.job_title {
        card.job_title = job;
    }
    if let Some(emails) = &wish.emails {
        card.emails = words::to_emails(emails);
    }
    if let Some(phones) = &wish.phones {
        card.phones = words::to_phones(phones);
    }
    if let Some(addresses) = &wish.addresses {
        card.addresses = words::to_addresses(addresses);
    }
    if let Some(pages) = &wish.pages {
        card.pages = words::to_pages(pages);
    }
    if let Some(chats) = &wish.chats {
        card.chats = words::to_chats(chats);
    }
    if let Some(notes) = wish.notes {
        card.notes = notes;
    }
    let unsupported = ContactRefusal::Unsupported(ContactField::Birthday);
    match wish.birthday {
        None => {}
        Some(ContactDay::Unsaid) => card.birthday = None,
        Some(ContactDay::Day(day)) => {
            card.birthday = Some(words::to_day(day).ok_or(unsupported)?);
        }
        Some(ContactDay::Words(_)) => return Err(unsupported),
    }
    Ok(())
}

fn in_part(record: &Record) -> Vec<ContactField> {
    let fields = record.in_part.iter().flat_map(|field| fields_of(*field));
    fields.copied().collect()
}

/// What Google says a second time of the contact itself, where a card has room for one.
fn others(kept: &str) -> Vec<ContactMore> {
    let kept: serde_json::Value = serde_json::from_str(kept).unwrap_or_default();
    let entries = |name: &str| {
        let all = kept["person"][name].as_array().into_iter().flatten();
        // What comes from the person's profile is not the user's.
        let own = all.filter(|entry| {
            let kind = &entry["metadata"]["source"]["type"];
            kind.is_null() || kind == "CONTACT"
        });
        own.skip(1).cloned().collect::<Vec<_>>()
    };
    let text = |entry: &serde_json::Value, name: &str| {
        words::clean(entry[name].as_str().unwrap_or_default())
    };
    let mut all = Vec::new();
    for entry in entries("nicknames") {
        all.extend(more(ContactField::Nickname, &text(&entry, "value")));
    }
    for entry in entries("organizations") {
        let company = [text(&entry, "name"), text(&entry, "department")];
        let company: Vec<_> = company.into_iter().filter(|one| !one.is_empty()).collect();
        all.extend(more(ContactField::Company, &company.join(", ")));
        all.extend(more(ContactField::JobTitle, &text(&entry, "title")));
    }
    for entry in entries("biographies") {
        all.extend(more(ContactField::Notes, &text(&entry, "value")));
    }
    all
}

fn stored(record: &Record) -> Option<StoredContact> {
    let card = card(&record.card);
    let kept = record.to_stored();
    let groups = record.groups.iter();
    let groups = groups.filter(|id| **id != GroupId::my_contacts() && **id != GroupId::starred());
    Some(StoredContact {
        contact: ContactRecord {
            id: remote_id(record.id.as_str())?,
            uid: None,
            shown_name: card.shown_name(),
            card,
            groups: groups
                .filter_map(|id| remote_id(id.as_str()).map(GroupKey::Item))
                .collect(),
            is_favourite: record.is_starred(),
            in_part: in_part(record),
            more: others(&kept),
            written_at: record.modified_at,
        },
        kept: Kept::new(kept),
    })
}

/// A contact, after the other ids it had.
fn news(record: &Record) -> Vec<ContactNews> {
    let Some(stored) = stored(record) else {
        return Vec::new();
    };
    let to = stored.contact.id.clone();
    let earlier = record.earlier_ids.iter();
    let earlier = earlier.filter_map(|id| remote_id(id.as_str()));
    let mut news: Vec<_> = earlier
        .filter(|from| *from != to)
        .map(|from| ContactNews::Renamed {
            from,
            to: to.clone(),
        })
        .collect();
    news.push(ContactNews::Contact(Box::new(stored)));
    news
}

fn group(group: &Group) -> Option<GroupRecord> {
    Some(GroupRecord {
        id: remote_id(group.id.as_str())?,
        name: words::line(&group.name),
        members: None,
    })
}

fn group_news(now: &Group) -> Vec<ContactNews> {
    let now = group(now).map(Box::new).map(ContactNews::Group);
    now.into_iter().collect()
}

/// Whether it is a contact of Google's that says something else than what is shown; `None` when nothing of that is known.
pub(super) fn holds_more(kept: &Kept) -> Option<bool> {
    let card = Record::from_stored(kept.as_str())?.card;
    let is_more = !(card.occasions.is_empty() && card.related.is_empty() && card.custom.is_empty());
    is_more.then_some(true)
}

pub(super) fn read_kept(kept: &Kept, id: &RemoteId) -> Result<Record, ContactRefusal> {
    Record::from_stored(kept.as_str())
        .filter(|record| record.id.as_str() == id.as_str())
        .ok_or(ContactRefusal::Kept)
}

/// The contact as the user saw it, with what they wrote themselves since.
fn read_seen(seen: &Seen<ContactField>, id: &RemoteId) -> Result<Record, ContactRefusal> {
    let mut record = read_kept(&seen.first, id)?;
    for own in &seen.own {
        let answer = read_kept(&own.answer, id)?;
        let apart = super::told_apart(
            &own.fields,
            fields_of(Field::Work),
            &card(&record.card),
            &card(&answer.card),
        );
        let ours: Vec<_> = apart.collect();
        let is_ours = |field: &Field| fields_of(*field).iter().any(|field| ours.contains(field));
        let fields: Vec<_> = Field::ALL.into_iter().filter(is_ours).collect();
        record.take_over(&fields, &answer);
    }
    Ok(record)
}

/// How long it is until a contact that was made at `last` would be seen for certain.
fn left_of_lag(last: Timestamp, now: Timestamp) -> Duration {
    let since = now.unix_millis().saturating_sub(last.unix_millis());
    // A clock that was set back makes nobody wait longer.
    let since = Duration::from_millis(u64::try_from(since).unwrap_or(0));
    LAG.saturating_sub(since)
}

impl<G> Google<G> {
    pub(super) const fn new(
        client: ContactsClient<G>,
        can: my_mail_google::ContactAbilities,
        in_organisation: bool,
    ) -> Self {
        Self {
            client,
            can,
            in_organisation,
        }
    }

    pub(super) const fn abilities(&self) -> ContactAbilities {
        abilities(self.can, self.in_organisation)
    }
}

impl<G: AccessTokens> Google<G> {
    pub(super) async fn round(
        &self,
        cursor: Option<&Cursor>,
    ) -> Result<ContactRound, ContactError> {
        let token = cursor
            .and_then(Cursor::read)
            .and_then(|Mark::Google { token }| Token::new(&token));
        let round = match self.client.contact_round(token.as_ref()).await {
            Err(GoogleError::CursorExpired { .. }) if token.is_some() => {
                self.client.contact_round(None).await?
            }
            round => round?,
        };
        // Afterwards, so that nobody is in a group that is not known.
        let groups = self.client.groups().await?;
        let known: Vec<_> = groups.all.iter().filter_map(group).collect();
        let mut news = if groups.unreadable == 0 && known.len() == groups.all.len() {
            vec![ContactNews::AllGroups(known)]
        } else {
            // One that is missing here may only be unreadable.
            let known = known.into_iter().map(Box::new);
            known.map(ContactNews::Group).collect()
        };
        let changes = round.changes;
        let (contacts, unnamed) = aside(move || read(&changes)).await?;
        news.extend(contacts);
        Ok(ContactRound {
            news,
            cursor: Cursor::write(&Mark::Google {
                token: round.cursor.as_str().to_owned(),
            })?,
            is_full: round.is_full,
            begins: round.is_full,
            unnamed: round.unnamed + unnamed,
            has_more: false,
            stuck: Vec::new(),
        })
    }

    pub(super) async fn contact(&self, id: &RemoteId) -> Result<ContactNews, ContactError> {
        let record = self.client.contact(&contact_id(id)?).await?;
        let Some(record) = record else {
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
        match &call.work {
            ContactWork::Create { key, card, groups } => {
                self.create(key, card, groups, attempt).await
            }
            ContactWork::Change { id, wish } => self.change(kept(id)?, wish).await,
            ContactWork::Delete { id } => {
                let seen = kept(id)?;
                // Google gives contacts other ids, and only its list says so: one that isn't there may not have been deleted.
                if self.client.contact(&seen.id).await?.is_none() {
                    return Ok(ContactOutcome::Gone);
                }
                Ok(match self.client.delete_contact(&seen).await? {
                    Outcome::ChangedElsewhere { now, .. } => ContactOutcome::ChangedElsewhere {
                        fields: card(&seen.card).differences(&card(&now.card)),
                        news: news(&now),
                    },
                    Outcome::Gone | Outcome::Changed(_) => {
                        done(vec![ContactNews::Removed(id.clone())], true)
                    }
                })
            }
            ContactWork::Favourite { id, is_favourite } => {
                if !self.client.star(&contact_id(id)?, *is_favourite).await? {
                    return Ok(ContactOutcome::Gone);
                }
                let news = ContactNews::Favourite {
                    id: id.clone(),
                    is_favourite: *is_favourite,
                };
                Ok(done(vec![news], true))
            }
            ContactWork::CreateGroup { name, members, .. } => {
                let ids = contact_ids(members)?;
                // It can be made again: Google gives the one that has the name.
                let made = self.client.create_group(&words::line(name)).await?;
                let news = group_news(&made);
                if ids.is_empty() {
                    return Ok(done(news, true));
                }
                self.members(&made.id, &ids, &[], news).await
            }
            ContactWork::RenameGroup {
                group, from, to, ..
            } => self.rename(&group_id(group)?, from, &words::line(to)).await,
            ContactWork::DeleteGroup { group, .. } => {
                let id = group_id(group)?;
                self.client.delete_group(&id).await?;
                let news = remote_id(id.as_str()).map(ContactNews::Removed);
                Ok(done(news.into_iter().collect(), true))
            }
            ContactWork::ChangeMembers { group, join, leave } => {
                let (join, leave) = (contact_ids(join)?, contact_ids(leave)?);
                self.members(&group_id(group)?, &join, &leave, Vec::new())
                    .await
            }
        }
    }

    async fn create(
        &self,
        key: &NewItemKey,
        wished: &ContactCard,
        groups: &[GroupKey],
        attempt: Attempt,
    ) -> Result<ContactOutcome, ContactError> {
        let name = ContactName::from_stored(&key.id());
        let name = name.ok_or(ContactRefusal::Invalid("no key of a new contact"))?;
        let groups = groups.iter().map(group_id).collect::<Result<Vec<_>, _>>()?;
        let mut new = Card::default();
        let wish = ContactWish::all_of(wished);
        say(&mut new, wish.clone())?;
        let saved = |record: &Record| {
            let is_as_wished = is_as_wished(&card(&record.card), &card(&new), &wish);
            let is_in = groups.iter().all(|group| record.groups.contains(group));
            done(news(record), is_as_wished && is_in)
        };
        if let Attempt::Again { last } = attempt {
            match self.client.settle_new_contact(&name).await? {
                SettledContact::Done(record) => return Ok(saved(&record)),
                SettledContact::NotSeen => {
                    let now = jiff::Timestamp::now().as_millisecond();
                    let retry_after = left_of_lag(last, Timestamp::from_unix_millis(now));
                    if !retry_after.is_zero() {
                        return Err(ContactError::NotKnownYet { retry_after });
                    }
                }
            }
        }
        let record = self.client.create_contact(&new, &groups, &name).await?;
        Ok(saved(&record))
    }

    async fn change(
        &self,
        mut seen: Record,
        wish: &ContactWish,
    ) -> Result<ContactOutcome, ContactError> {
        check_change(&card(&seen.card), &in_part(&seen), wish)?;
        for _ in 0..LOOKS {
            let before = card(&seen.card);
            let mut wanted = seen.card.clone();
            say(&mut wanted, wish.beyond(&before))?;
            let now = match self.client.change_contact(&seen, &wanted).await? {
                Outcome::Gone => return Ok(ContactOutcome::Gone),
                Outcome::Changed(now) => {
                    let is_as_wished = is_as_wished(&card(&now.card), &card(&wanted), wish);
                    return Ok(done(news(&now), is_as_wished));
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

    async fn rename(
        &self,
        id: &GroupId,
        from: &str,
        to: &str,
    ) -> Result<ContactOutcome, ContactError> {
        let groups = self.client.groups().await?;
        let Some(now) = groups.all.iter().find(|group| group.id == *id) else {
            if groups.unreadable > 0 {
                return Err(ContactRefusal::Invalid("the group cannot be read").into());
            }
            return Ok(ContactOutcome::Gone);
        };
        let name = words::line(&now.name);
        if name == to {
            return Ok(done(group_news(now), true));
        }
        if name != words::line(from) {
            return Ok(ContactOutcome::ChangedElsewhere {
                news: group_news(now),
                fields: Vec::new(),
            });
        }
        Ok(match self.client.rename_group(id, to).await? {
            Some(now) => done(group_news(&now), now.name == to),
            None => ContactOutcome::Gone,
        })
    }

    async fn members(
        &self,
        id: &GroupId,
        join: &[ContactId],
        leave: &[ContactId],
        mut news: Vec<ContactNews>,
    ) -> Result<ContactOutcome, ContactError> {
        let answer = match self.client.change_members(id, join, leave).await {
            Ok(answer) => answer,
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => {
                return Ok(ContactOutcome::Gone);
            }
            Err(error) => return Err(error.into()),
        };
        let ids = |ids: &[ContactId], is_meant: &dyn Fn(&ContactId) -> bool| {
            let ids = ids.iter().filter(|id| is_meant(id));
            let ids = ids.filter_map(|id| remote_id(id.as_str()));
            ids.collect::<Vec<RemoteId>>()
        };
        news.extend(remote_id(id.as_str()).map(|group| ContactNews::Members {
            group: GroupKey::Item(group),
            joined: ids(join, &|id| !answer.gone.contains(id)),
            left: ids(leave, &|id| !answer.kept.contains(id)),
        }));
        let mut missing = ids(join, &|id| answer.gone.contains(id));
        let is_as_wished = missing.is_empty() && answer.kept.is_empty();
        missing.extend(ids(leave, &|id| answer.gone.contains(id)));
        Ok(ContactOutcome::Done(ContactSaved {
            news,
            is_as_wished,
            missing,
        }))
    }

    pub(super) async fn search_directory(
        &self,
        query: &str,
    ) -> Result<DirectoryAnswer, ContactError> {
        let found = self.client.search_directory(query).await?;
        let people = found.people.into_iter().map(|person| {
            let phones = person.phones.iter().map(|number| ContactPhone {
                number: words::line(number),
                label: ContactLabel::Work,
                is_preferred: false,
            });
            let card = ContactCard {
                name: PersonName {
                    given: person.given_name,
                    family: person.surname,
                    ..PersonName::default()
                },
                company: person.company,
                department: person.department,
                job_title: person.job_title,
                emails: super::directory_emails(&person.emails, &ContactLabel::Work),
                phones: phones.collect(),
                ..ContactCard::default()
            };
            super::found(person.name, card)
        });
        Ok(DirectoryAnswer {
            people: people.collect(),
            is_cut: found.is_cut,
        })
    }
}

/// What a round says, and how much of it cannot be named here.
fn read(changes: &[ContactChange]) -> (Vec<ContactNews>, usize) {
    let mut unnamed = 0;
    let mut all = Vec::with_capacity(changes.len());
    for change in changes {
        let one: Vec<ContactNews> = match change {
            ContactChange::Upsert(record) => news(record),
            ContactChange::Removed(id) => {
                let id = remote_id(id.as_str());
                id.map(ContactNews::Removed).into_iter().collect()
            }
            ContactChange::Unreadable(id) => {
                let id = remote_id(id.as_str());
                id.map(ContactNews::Unreadable).into_iter().collect()
            }
        };
        unnamed += usize::from(one.is_empty());
        all.extend(one);
    }
    (all, unnamed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_waits_longer_than_google_lags() {
        let at = |minutes: i64| Timestamp::from_unix_millis(minutes * 60_000);
        assert_eq!(left_of_lag(at(0), at(3)), Duration::from_mins(7));
        assert_eq!(left_of_lag(at(0), at(10)), Duration::ZERO);
        assert_eq!(left_of_lag(at(0), at(999)), Duration::ZERO);
        // The clock was set back meanwhile.
        assert_eq!(left_of_lag(at(500), at(0)), LAG);
    }
}
