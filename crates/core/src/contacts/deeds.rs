//! What is done at once, and how it is taken back.
//!
//! **What would take something away waits about a minute** before the server hears of it: deleting somebody or a group, and making one of
//! two. Undo is then as if nothing had happened. Everything else goes at once; taken back in time it is never sent, and later the opposite
//! is done.

use std::collections::BTreeSet;

use my_mail_model::{
    AccountId, ContactCall, ContactCard, ContactEmail, ContactGroupId, ContactGroups, ContactId,
    ContactLabel, ContactPlaceId, ContactWork, EmailAddress, GroupKey, Kept, Member, NewItemKey,
    PersonName, RemoteId, Timestamp,
};
use my_mail_store::{
    ItemCall, ItemsAdded, NewItemChange, OpenContact, OpenGroup, Store, StoreError, WaitingItem,
};

use super::accounts::{Accounts, Book};
use super::form::{FormCard, united};
use super::open_form::{can_hold, change, made, member};
use super::shown::{can_change, count, is_favourite, own, part, together};
use super::view::{Deed, Did, NotDone};

/// So long can a deletion be taken back.
const UNDO: i64 = 60_000;

/// What a deed comes to, before anything of it is written.
#[derive(Default)]
struct Plan {
    changes: Vec<NewItemChange>,
    /// The stars of this computer to set, or to take.
    stars: Vec<(ContactId, bool)>,
    /// These become different people, or may be one again.
    apart: Option<(Vec<ContactId>, bool)>,
    /// The server hears of it only when it can't be taken back any more.
    waits: bool,
    back: Back,
    /// Whom `back` names, and as what.
    named: Vec<(ContactId, RemoteId)>,
}

/// How something that was already sent is taken back.
#[derive(Debug, Default)]
enum Back {
    /// Not at all.
    #[default]
    Never,
    /// By the opposite change.
    By(Vec<NewItemChange>),
    /// What was made is deleted.
    Unmake,
    /// Nothing was sent.
    Here,
}

/// What Undo needs of something that was done.
#[derive(Debug)]
pub(super) struct Undo {
    step: Option<i64>,
    stars: Vec<(ContactId, bool)>,
    apart: Option<(Vec<ContactId>, bool)>,
    back: Back,
    /// Whom `back` names, and as what: what is new gets another id once the server has it.
    named: Vec<(ContactId, RemoteId)>,
    contact: Option<ContactId>,
    group: Option<ContactGroupId>,
}

/// What was done.
pub(super) struct Done {
    pub(super) what: Did,
    /// `None` when it can't be taken back.
    pub(super) undo: Option<Undo>,
    /// These accounts have something to send.
    pub(super) accounts: BTreeSet<AccountId>,
}

/// Why it wasn't.
#[derive(Debug)]
pub(super) enum Failure {
    Not(NotDone),
    Store(StoreError),
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound { .. } => Self::Not(NotDone::Gone),
            error => Self::Store(error),
        }
    }
}

impl From<NotDone> for Failure {
    fn from(why: NotDone) -> Self {
        Self::Not(why)
    }
}

/// The accounts and the time everything is done with.
pub(super) struct Doing<'a> {
    pub(super) store: &'a Store,
    pub(super) accounts: &'a Accounts,
    pub(super) now: Timestamp,
}

/// Stores changes as one step, and says which accounts have something to send. `None` for no changes.
pub(super) async fn send(
    store: &Store,
    changes: Vec<NewItemChange>,
    due_at: Option<Timestamp>,
) -> Result<Option<i64>, Failure> {
    if changes.is_empty() {
        return Ok(None);
    }
    match store.add_item_changes(changes, due_at).await? {
        ItemsAdded::Step(step) => Ok(Some(step)),
        ItemsAdded::Gone | ItemsAdded::Changed | ItemsAdded::StillMoving => {
            Err(NotDone::Gone.into())
        }
    }
}

/// What a step makes or is about.
pub(super) async fn of_step(
    store: &Store,
    step: Option<i64>,
) -> Result<Option<WaitingItem>, StoreError> {
    let Some(step) = step else {
        return Ok(None);
    };
    let waiting = store.waiting_items().await?;
    Ok(waiting.into_iter().find(|item| item.step == step))
}

impl Doing<'_> {
    pub(super) async fn does(&self, deed: &Deed) -> Result<Done, Failure> {
        match self.does_once(deed).await {
            // The server may have given somebody new their id between the reading and the writing.
            Err(Failure::Not(NotDone::Gone)) => self.does_once(deed).await,
            done => done,
        }
    }

    async fn does_once(&self, deed: &Deed) -> Result<Done, Failure> {
        let (plan, mut what) = match deed {
            Deed::Delete(contacts) => self.delete(contacts).await?,
            Deed::Star { contacts, on } => self.star(contacts, *on).await?,
            Deed::Members { group, join, leave } => self.members(*group, join, leave).await?,
            Deed::MakeGroup {
                account,
                name,
                contacts,
            } => self.make_group(*account, name, contacts).await?,
            Deed::RenameGroup { group, name } => self.rename_group(*group, name).await?,
            Deed::DeleteGroup(group) => self.delete_group(*group).await?,
            Deed::Separate(contact) => self.separate(*contact).await?,
            Deed::KeepApart(one, other) => {
                let plan = Plan {
                    apart: Some((vec![*one, *other], true)),
                    back: Back::Here,
                    ..Plan::default()
                };
                (plan, Did::KeptApart)
            }
            Deed::Join { one, other } => self.join(*one, *other).await?,
            Deed::Add {
                name,
                address,
                account,
            } => self.add(name, address, *account).await?,
            Deed::Copy { contact, to } => self.copy(*contact, *to).await?,
        };
        let accounts = plan.changes.iter().map(|change| change.account).collect();
        let due_at = plan
            .waits
            .then(|| Timestamp::from_unix_millis(self.now.unix_millis().saturating_add(UNDO)));
        let step = send(self.store, plan.changes, due_at).await?;
        for (contact, is_on) in &plan.stars {
            self.store.set_star_here(*contact, *is_on).await?;
        }
        if let Some((contacts, are_apart)) = &plan.apart {
            let contacts = contacts.clone();
            self.store.set_contacts_apart(contacts, *are_apart).await?;
        }
        let item = of_step(self.store, step).await?;
        let made = item.as_ref().and_then(|item| item.contact);
        let group = item.as_ref().and_then(|item| item.group);
        match &mut what {
            Did::Added { contact, .. } | Did::Copied { contact, .. } => *contact = made,
            Did::MadeGroup { group: new, .. } => *new = group,
            _ => {}
        }
        let can_undo = plan.waits || !matches!(plan.back, Back::Never);
        Ok(Done {
            what,
            undo: can_undo.then_some(Undo {
                step,
                stars: plan.stars,
                apart: plan.apart,
                back: plan.back,
                named: plan.named,
                contact: made,
                group,
            }),
            accounts,
        })
    }

    /// The people these contacts belong to, each once, with the name they are shown by.
    async fn people(&self, contacts: &[ContactId]) -> Result<Vec<Person>, Failure> {
        let mut people: Vec<Person> = Vec::new();
        for contact in contacts {
            if people
                .iter()
                .any(|one| one.parts.iter().any(|part| part.id == *contact))
            {
                continue;
            }
            let parts = self.store.open_person(*contact).await?;
            if let Some(name) = self.name(&parts) {
                people.push(Person { name, parts });
            }
        }
        if people.is_empty() {
            return Err(NotDone::Gone.into());
        }
        Ok(people)
    }

    fn name(&self, parts: &[OpenContact]) -> Option<String> {
        (!parts.is_empty()).then(|| together(self.accounts, parts).shown_name())
    }

    fn change(
        &self,
        account: AccountId,
        place: &RemoteId,
        work: ContactWork,
        kept: Option<Kept>,
    ) -> NewItemChange {
        change(account, place, work, kept, self.now)
    }

    fn deletion(&self, part: &OpenContact, book: &Book) -> NewItemChange {
        let work = ContactWork::Delete {
            id: part.record.id.clone(),
        };
        self.change(part.account, &book.remote, work, part.kept.clone())
    }

    async fn delete(&self, contacts: &[ContactId]) -> Result<(Plan, Did), Failure> {
        let people = self.people(contacts).await?;
        let mut changes = Vec::new();
        for person in &people {
            for (part, book, _) in self.accounts.known_parts(&person.parts) {
                if book.place.rights.delete {
                    changes.push(self.deletion(part, book));
                }
            }
        }
        let account = changes.first().ok_or(NotDone::NotAllowed)?.account;
        let plan = Plan {
            changes,
            waits: true,
            ..Plan::default()
        };
        let what = Did::Deleted {
            account,
            name: first_name(&people),
            people: count(people.len()),
        };
        Ok((plan, what))
    }

    async fn star(&self, contacts: &[ContactId], on: bool) -> Result<(Plan, Did), Failure> {
        let people = self.people(contacts).await?;
        let mut plan = Plan::default();
        let mut back = Vec::new();
        for person in &people {
            for (part, book, can) in self.accounts.known_parts(&person.parts) {
                let id = &part.record.id;
                let set = |is_favourite| {
                    let id = id.clone();
                    let work = ContactWork::Favourite { id, is_favourite };
                    self.change(part.account, &book.remote, work, None)
                };
                // A star of this computer from before the account kept some goes as well.
                if can.favourites && part.record.is_favourite != on {
                    plan.changes.push(set(on));
                    plan.named.push((part.id, id.clone()));
                    back.push(set(!on));
                }
                if part.is_star_here != on && (!can.favourites || !on) {
                    plan.stars.push((part.id, on));
                }
            }
        }
        if plan.changes.is_empty() && plan.stars.is_empty() {
            return Err(NotDone::Nothing.into());
        }
        plan.back = Back::By(back);
        let what = Did::Starred {
            name: first_name(&people),
            people: count(people.len()),
            on,
            is_here: !plan.stars.is_empty(),
        };
        Ok((plan, what))
    }

    async fn group(&self, group: ContactGroupId) -> Result<OpenGroup, Failure> {
        let open = self.store.open_contact_group(group).await?;
        let open = open.ok_or(NotDone::Gone)?;
        if !can_change(self.accounts, &open) {
            return Err(NotDone::NotAllowed.into());
        }
        Ok(open)
    }

    /// The address book a call about a group names.
    fn place_of(&self, group: &OpenGroup) -> Result<RemoteId, Failure> {
        if let Some(place) = &group.place {
            return Ok(place.clone());
        }
        if let Some((_, member)) = group.members.first() {
            return Ok(member.place.clone());
        }
        let known = self.accounts.get(group.group.account);
        let first = known.and_then(|known| known.places.first());
        Ok(first.ok_or(NotDone::NotAllowed)?.remote.clone())
    }

    /// These people's contacts in an account, as a call names them.
    async fn in_account(
        &self,
        account: AccountId,
        contacts: &[ContactId],
    ) -> Result<Vec<(ContactId, Member)>, Failure> {
        let mut all: Vec<(ContactId, Member)> = Vec::new();
        for contact in contacts {
            let parts = self.store.open_person(*contact).await?;
            let own = |part: &&OpenContact| part.account == account;
            // The very contact that was meant, or the person's one there.
            let meant = parts.iter().find(|part| part.id == *contact);
            let Some(part) = meant.filter(own).or(parts.iter().find(own)) else {
                continue;
            };
            if let Some(book) = self.accounts.book(part.place) {
                let member = member(book, part);
                if all.iter().all(|(_, known)| *known != member) {
                    all.push((part.id, member));
                }
            }
        }
        Ok(all)
    }

    async fn members(
        &self,
        group: ContactGroupId,
        join: &[ContactId],
        leave: &[ContactId],
    ) -> Result<(Plan, Did), Failure> {
        let open = self.group(group).await?;
        let place = self.place_of(&open)?;
        let account = open.group.account;
        let is_in = |one: &Member| {
            let mut members = open.members.iter();
            members.any(|(_, there)| (&there.place, &there.id) == (&one.place, &one.id))
        };
        let mut join = self.in_account(account, join).await?;
        join.retain(|(_, one)| can_hold(&open, one) && !is_in(one));
        let mut leave = self.in_account(account, leave).await?;
        leave.retain(|(_, one)| is_in(one));
        let named = join.iter().chain(&leave);
        let named = named
            .map(|(contact, one)| (*contact, one.id.clone()))
            .collect();
        let only = |all: Vec<(ContactId, Member)>| all.into_iter().map(|(_, one)| one).collect();
        let (join, leave): (Vec<Member>, Vec<Member>) = (only(join), only(leave));
        if join.is_empty() && leave.is_empty() {
            return Err(NotDone::Nothing.into());
        }
        let what = Did::Members {
            group,
            name: open.group.name.clone(),
            joined: count(join.len()),
            left: count(leave.len()),
        };
        let work = |join: &[Member], leave: &[Member]| {
            let work = ContactWork::ChangeMembers {
                group: open.key.clone(),
                join: join.to_vec(),
                leave: leave.to_vec(),
            };
            self.change(account, &place, work, None)
        };
        let plan = Plan {
            changes: vec![work(&join, &leave)],
            back: Back::By(vec![work(&leave, &join)]),
            named,
            ..Plan::default()
        };
        Ok((plan, what))
    }

    async fn is_taken(
        &self,
        account: AccountId,
        name: &str,
        but: Option<ContactGroupId>,
    ) -> Result<bool, StoreError> {
        let name = name.to_lowercase();
        let groups = self.store.contact_groups().await?;
        let is_so = |group: &my_mail_store::ShownGroup| {
            group.account == account && Some(group.id) != but && group.name.to_lowercase() == name
        };
        Ok(groups.iter().any(is_so))
    }

    async fn make_group(
        &self,
        account: AccountId,
        name: &str,
        contacts: &[ContactId],
    ) -> Result<(Plan, Did), Failure> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NotDone::NoName.into());
        }
        let known = self.accounts.get(account).ok_or(NotDone::Gone)?;
        let can = known.can.ok_or(NotDone::NotAllowed)?;
        if can.groups == ContactGroups::None {
            return Err(NotDone::NoGroups.into());
        }
        if self.is_taken(account, name, None).await? {
            return Err(NotDone::NameTaken.into());
        }
        let members = self.in_account(account, contacts).await?;
        let members: Vec<Member> = members.into_iter().map(|(_, one)| one).collect();
        let mut books = known.places.iter();
        let place = match members.first() {
            Some(first) => books.find(|book| book.remote == first.place),
            None => books.find(|book| book.place.rights.add),
        };
        let place = place.filter(|book| book.place.rights.change || book.place.rights.add);
        let place = &place.ok_or(NotDone::NotAllowed)?.remote;
        let work = if known.names_groups() {
            if members.is_empty() {
                // It is there as long as somebody has its name.
                return Err(NotDone::Nothing.into());
            }
            ContactWork::ChangeMembers {
                group: GroupKey::Name(name.to_owned()),
                join: members.clone(),
                leave: Vec::new(),
            }
        } else {
            ContactWork::CreateGroup {
                key: NewItemKey::random(self.now),
                name: name.to_owned(),
                members: members
                    .iter()
                    .filter(|one| one.place == *place)
                    .cloned()
                    .collect(),
            }
        };
        let plan = Plan {
            changes: vec![self.change(account, place, work, None)],
            back: Back::Unmake,
            ..Plan::default()
        };
        let what = Did::MadeGroup {
            group: None,
            name: name.to_owned(),
            people: count(members.len()),
        };
        Ok((plan, what))
    }

    async fn rename_group(
        &self,
        group: ContactGroupId,
        name: &str,
    ) -> Result<(Plan, Did), Failure> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NotDone::NoName.into());
        }
        let open = self.group(group).await?;
        if open.group.name == name {
            return Err(NotDone::Nothing.into());
        }
        let account = open.group.account;
        if self.is_taken(account, name, Some(group)).await? {
            return Err(NotDone::NameTaken.into());
        }
        let place = self.place_of(&open)?;
        let members: Vec<Member> = open.members.iter().map(|(_, one)| one.clone()).collect();
        let work = |group: GroupKey, from: &str, to: &str| {
            let work = ContactWork::RenameGroup {
                group,
                from: from.to_owned(),
                to: to.to_owned(),
                members: members.clone(),
            };
            self.change(account, &place, work, None)
        };
        let before = &open.group.name;
        // One that is a name is another one afterwards.
        let after = match &open.key {
            GroupKey::Name(_) => GroupKey::Name(name.to_owned()),
            key @ GroupKey::Item(_) => key.clone(),
        };
        let plan = Plan {
            changes: vec![work(open.key.clone(), before, name)],
            back: Back::By(vec![work(after, name, before)]),
            ..Plan::default()
        };
        let what = Did::RenamedGroup {
            name: name.to_owned(),
        };
        Ok((plan, what))
    }

    async fn delete_group(&self, group: ContactGroupId) -> Result<(Plan, Did), Failure> {
        let open = self.group(group).await?;
        let place = self.place_of(&open)?;
        let work = ContactWork::DeleteGroup {
            group: open.key,
            members: open.members.into_iter().map(|(_, one)| one).collect(),
        };
        let plan = Plan {
            changes: vec![self.change(open.group.account, &place, work, None)],
            waits: true,
            ..Plan::default()
        };
        let what = Did::DeletedGroup {
            name: open.group.name,
        };
        Ok((plan, what))
    }

    async fn separate(&self, contact: ContactId) -> Result<(Plan, Did), Failure> {
        let parts = self.store.open_person(contact).await?;
        let name = self.name(&parts).ok_or(NotDone::Gone)?;
        if parts.len() < 2 {
            return Err(NotDone::Nothing.into());
        }
        let plan = Plan {
            apart: Some((parts.iter().map(|part| part.id).collect(), true)),
            back: Back::Here,
            ..Plan::default()
        };
        let what = Did::Separated {
            name,
            people: count(parts.len()),
        };
        Ok((plan, what))
    }

    async fn join(&self, one: ContactId, other: ContactId) -> Result<(Plan, Did), Failure> {
        let stays = part(self.store, one).await?.ok_or(NotDone::Gone)?;
        let goes = part(self.store, other).await?.ok_or(NotDone::Gone)?;
        if one == other || stays.account != goes.account {
            return Err(NotDone::Nothing.into());
        }
        let account = stays.account;
        let can = self.accounts.can(account).ok_or(NotDone::NotAllowed)?;
        let book = self.accounts.book(stays.place).ok_or(NotDone::NotAllowed)?;
        let others = self.accounts.book(goes.place).ok_or(NotDone::NotAllowed)?;
        if !book.place.rights.change || !others.place.rights.delete {
            return Err(NotDone::NotAllowed.into());
        }
        let union = united(&own(&stays, can), &goes.record.card);
        let mut plan = Plan {
            waits: true,
            ..Plan::default()
        };
        if !union.wish.is_empty() {
            let work = ContactWork::Change {
                id: stays.record.id.clone(),
                wish: Box::new(union.wish),
            };
            let kept = stays.kept.clone();
            plan.changes
                .push(self.change(account, &book.remote, work, kept));
        }
        let member = member(book, &stays);
        for group in goes
            .groups
            .iter()
            .filter(|group| !stays.groups.contains(group))
        {
            let Some(open) = self.store.open_contact_group(*group).await? else {
                continue;
            };
            if can_hold(&open, &member) {
                let place = open.place.unwrap_or_else(|| book.remote.clone());
                let work = ContactWork::ChangeMembers {
                    group: open.key,
                    join: vec![member.clone()],
                    leave: Vec::new(),
                };
                plan.changes.push(self.change(account, &place, work, None));
            }
        }
        if is_favourite(&goes) && !is_favourite(&stays) {
            if can.favourites {
                let work = ContactWork::Favourite {
                    id: stays.record.id.clone(),
                    is_favourite: true,
                };
                plan.changes
                    .push(self.change(account, &book.remote, work, None));
            } else {
                plan.stars.push((stays.id, true));
            }
        }
        plan.changes.push(self.deletion(&goes, others));
        let what = Did::Joined {
            name: union.card.shown_name(),
        };
        Ok((plan, what))
    }

    async fn add(
        &self,
        name: &str,
        address: &str,
        account: Option<AccountId>,
    ) -> Result<(Plan, Did), Failure> {
        let address = address.trim();
        if address.parse::<EmailAddress>().is_err() {
            return Err(NotDone::NoAddress.into());
        }
        let known = self.store.contacts_with(vec![address.to_owned()]).await?;
        if known.iter().any(Option::is_some) {
            return Err(NotDone::Nothing.into());
        }
        let books = self.accounts.open_books(account);
        let (book, can) = books.first().ok_or(NotDone::NotAllowed)?;
        let card = ContactCard {
            name: named(name, address),
            emails: vec![ContactEmail {
                address: address.to_owned(),
                label: ContactLabel::Other,
                is_preferred: false,
            }],
            ..ContactCard::default()
        };
        let made = made(book, *can, &FormCard::from(&card), Vec::new(), self.now);
        let plan = Plan {
            changes: vec![made.map_err(|_| NotDone::NoRoom)?],
            ..Plan::default()
        };
        let what = Did::Added {
            contact: None,
            name: card.shown_name(),
            account: book.place.account,
        };
        Ok((plan, what))
    }

    async fn copy(
        &self,
        contact: ContactId,
        to: Option<ContactPlaceId>,
    ) -> Result<(Plan, Did), Failure> {
        let parts = self.store.open_person(contact).await?;
        let name = self.name(&parts).ok_or(NotDone::Gone)?;
        let card = FormCard::from(&together(self.accounts, &parts));
        let is_there = |book: &Book| parts.iter().any(|part| part.place == book.place.id);
        let mut why = NotDone::NotAllowed;
        for (book, can) in self.accounts.open_books(None) {
            let is_meant = match to {
                Some(place) => book.place.id == place,
                // One account has them once.
                None => !parts.iter().any(|part| part.account == book.place.account),
            };
            if !is_meant || is_there(book) {
                continue;
            }
            match made(book, can, &card, Vec::new(), self.now) {
                Ok(change) => {
                    let plan = Plan {
                        changes: vec![change],
                        back: Back::Unmake,
                        ..Plan::default()
                    };
                    let what = Did::Copied {
                        contact: None,
                        name,
                        place: book.place.clone(),
                    };
                    return Ok((plan, what));
                }
                Err(_) => why = NotDone::NoRoom,
            }
        }
        Err(why.into())
    }

    /// Takes something back. The accounts whose waiting changes are others because of it; `None` when it is too late.
    pub(super) async fn undoes(&self, undo: Undo) -> Result<Option<BTreeSet<AccountId>>, Failure> {
        let mut accounts = BTreeSet::new();
        let is_unsent = match undo.step {
            Some(step) => {
                // Their engines count what waits, and have to hear that it doesn't any more.
                let waiting = self.store.waiting_items().await?;
                let own = waiting.iter().filter(|item| item.step == step);
                accounts.extend(own.map(|item| item.account));
                self.store.undo_item_step(step).await?
            }
            None => true,
        };
        if !is_unsent {
            let changes = match undo.back {
                Back::Never | Back::Here => return Ok(None),
                Back::By(changes) => self.by_now(changes, undo.group, &undo.named).await?,
                Back::Unmake => self.unmade(undo.contact, undo.group).await?,
            };
            accounts.extend(changes.iter().map(|change| change.account));
            match send(self.store, changes, None).await {
                Ok(Some(_)) => {}
                // It is over by itself.
                Ok(None) | Err(Failure::Not(_)) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        for (contact, is_on) in undo.stars {
            match self.store.set_star_here(contact, !is_on).await {
                // They went meanwhile.
                Ok(()) | Err(StoreError::NotFound { .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if let Some((contacts, are_apart)) = undo.apart {
            self.store.set_contacts_apart(contacts, !are_apart).await?;
        }
        Ok(Some(accounts))
    }

    /// The same changes by the ids the group and the people have by now.
    async fn by_now(
        &self,
        mut changes: Vec<NewItemChange>,
        group: Option<ContactGroupId>,
        named: &[(ContactId, RemoteId)],
    ) -> Result<Vec<NewItemChange>, Failure> {
        let mut calls: Vec<&mut ContactCall> = Vec::new();
        for change in &mut changes {
            if let ItemCall::Contact(call) = &mut change.call {
                calls.push(call);
            }
        }
        if let Some(group) = group
            && let Some(open) = self.store.open_contact_group(group).await?
            && matches!(open.key, GroupKey::Item(_))
        {
            for call in &mut calls {
                if let ContactWork::ChangeMembers { group, .. }
                | ContactWork::RenameGroup { group, .. } = &mut call.work
                {
                    group.clone_from(&open.key);
                }
            }
        }
        for (contact, before) in named {
            let Some(part) = part(self.store, *contact).await? else {
                continue;
            };
            let (now, uid) = (&part.record.id, part.record.uid.as_deref());
            if now != before {
                for call in &mut calls {
                    **call = call.renamed(before, now, uid);
                }
            }
        }
        Ok(changes)
    }

    /// Deletes what was made.
    async fn unmade(
        &self,
        contact: Option<ContactId>,
        group: Option<ContactGroupId>,
    ) -> Result<Vec<NewItemChange>, Failure> {
        if let Some(contact) = contact {
            let part = part(self.store, contact).await?;
            let book = part
                .as_ref()
                .and_then(|part| self.accounts.book(part.place));
            return Ok(part
                .as_ref()
                .zip(book)
                .map(|(part, book)| self.deletion(part, book))
                .into_iter()
                .collect());
        }
        let Some(group) = group else {
            return Ok(Vec::new());
        };
        match self.delete_group(group).await {
            Ok((plan, _)) => Ok(plan.changes),
            Err(Failure::Not(_)) => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }
}

/// Somebody a deed is about.
struct Person {
    name: String,
    parts: Vec<OpenContact>,
}

fn first_name(people: &[Person]) -> String {
    people
        .first()
        .map(|one| one.name.clone())
        .unwrap_or_default()
}

/// The name a message gives somebody, in its parts: "Fischer, Lena" and "Lena Fischer" are the same. An address is no name.
pub(super) fn named(name: &str, address: &str) -> PersonName {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(['"', '\'']);
    let (given, family) = if name.eq_ignore_ascii_case(address) {
        ("", "")
    } else if let Some((family, given)) = name.split_once(", ") {
        (given, family)
    } else {
        name.rsplit_once(' ').unwrap_or((name, ""))
    };
    PersonName {
        given: given.trim().to_owned(),
        family: family.trim().to_owned(),
        ..PersonName::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_its_parts() {
        for (name, given, family) in [
            ("Lena Fischer", "Lena", "Fischer"),
            ("Fischer,  Lena", "Lena", "Fischer"),
            (" Ana Maria  Duarte ", "Ana Maria", "Duarte"),
            ("Support", "Support", ""),
            ("\"Lena Fischer\"", "Lena", "Fischer"),
            ("Lena@example.com", "", ""),
            ("", "", ""),
        ] {
            let found = named(name, "lena@example.com");
            assert_eq!(
                (found.given.as_str(), found.family.as_str()),
                (given, family),
                "{name}"
            );
        }
    }
}
