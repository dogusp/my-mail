//! The form that is open: every version of what it showed, and what saving it comes to.
//!
//! **What was typed is compared with the version it was typed in**, and the kept text of that version goes with it. So the server is asked
//! as the user saw it: where somebody else changed the same meanwhile, the user is asked about it, and what only one of both changed stays.
//!
//! **A form that could be filled in once is not taken back.** Where the contact has to be read anew, it stays as it is until that is done, and what
//! is new comes in then.

use my_mail_model::{
    AccountId, ContactAbilities, ContactCall, ContactCard, ContactGroupId, ContactId,
    ContactPlaceId, ContactWish, ContactWork, GroupKey, Kept, Member, NewItemKey, RemoteId,
    Timestamp,
};
use my_mail_store::{ItemCall, NewItemChange, OpenContact, OpenGroup, Store, StoreError};

use super::accounts::{Accounts, Book};
use super::form::{Base, FormCard, Own, Trouble};
use super::shown::{groups, locked, own};
use super::view::{Form, FormPlace, FormState};

/// Whom a form is about.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum About {
    /// Somebody who is there.
    There(ContactId),
    /// Somebody new, with what was filled in, and the account it came from.
    New(Box<ContactCard>, Option<AccountId>),
}

/// The form.
#[derive(Debug)]
pub(super) struct OpenForm {
    pub(super) number: u64,
    pub(super) about: About,
    versions: Vec<Version>,
    /// What it said when it could be filled in last.
    shown: Option<Form>,
}

/// What the form showed at some time.
#[derive(Debug)]
struct Version {
    base: Base,
    parts: Vec<Seen>,
}

/// One of the contacts, as it was seen.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    contact: ContactId,
    account: AccountId,
    member: Member,
    kept: Option<Kept>,
    groups: Vec<ContactGroupId>,
}

/// What saving it comes to.
pub(super) enum Written {
    /// These changes, none when nothing is different.
    Changes(Vec<NewItemChange>),
    /// It can't be written as it is.
    Troubles(Vec<Trouble>),
}

/// What a call has for somebody.
pub(super) fn member(book: &Book, part: &OpenContact) -> Member {
    Member {
        place: book.remote.clone(),
        id: part.record.id.clone(),
        uid: part.record.uid.clone(),
    }
}

/// Whether somebody of the group's account can be in it. One that is a name on its people is in every address book.
pub(super) fn can_hold(group: &OpenGroup, member: &Member) -> bool {
    group
        .place
        .as_ref()
        .is_none_or(|place| *place == member.place)
}

/// A change in an address book.
pub(super) fn change(
    account: AccountId,
    place: &RemoteId,
    work: ContactWork,
    kept: Option<Kept>,
    at: Timestamp,
) -> NewItemChange {
    NewItemChange {
        account,
        call: ItemCall::Contact(ContactCall {
            place: place.clone(),
            work,
            at,
        }),
        kept,
    }
}

impl OpenForm {
    pub(super) const fn new(number: u64, about: About) -> Self {
        Self {
            number,
            about,
            versions: Vec::new(),
            shown: None,
        }
    }

    /// What the form shows now.
    pub(super) async fn read(
        &mut self,
        store: &Store,
        accounts: &Accounts,
    ) -> Result<Form, StoreError> {
        match &self.about {
            About::New(card, account) => {
                let books = accounts.open_books(*account);
                let own: Vec<AccountId> =
                    books.iter().map(|(book, _)| book.place.account).collect();
                Ok(Form {
                    form: self.number,
                    version: 0,
                    state: FormState::Ready,
                    contact: None,
                    card: FormCard::from(&**card),
                    place: books.first().map(|(book, _)| book.place.id),
                    places: places(books.iter().copied()),
                    groups: groups(store, &own, &[]).await?,
                    locked: Vec::new(),
                })
            }
            About::There(contact) => {
                let contact = *contact;
                self.read_there(contact, store, accounts).await
            }
        }
    }

    async fn read_there(
        &mut self,
        contact: ContactId,
        store: &Store,
        accounts: &Accounts,
    ) -> Result<Form, StoreError> {
        let parts = store.open_person(contact).await?;
        let known: Vec<_> = accounts.known_parts(&parts).collect();
        let open: Vec<_> = known
            .iter()
            .filter(|(_, book, _)| book.place.rights.change)
            .copied()
            .collect();
        let is_reading = |part: &OpenContact| part.has_to_be_read && part.stuck_since.is_none();
        let state = if open.is_empty() {
            FormState::Gone
        } else if open.iter().any(|(part, ..)| is_reading(part)) {
            FormState::Loading
        } else {
            FormState::Ready
        };
        if state == FormState::Loading
            && let Some(shown) = &self.shown
        {
            return Ok(shown.clone());
        }
        let owns: Vec<Own> = open.iter().map(|(part, _, can)| own(part, *can)).collect();
        let seen: Vec<Seen> = open
            .iter()
            .map(|(part, book, _)| Seen {
                contact: part.id,
                account: part.account,
                member: member(book, part),
                kept: part.kept.clone(),
                groups: part.groups.clone(),
            })
            .collect();
        let locked = locked(&owns);
        let before = self.versions.last();
        let base = Base::new(owns, before.map(|version| &version.base));
        if before.is_none_or(|before| before.base != base || before.parts != seen) {
            self.versions.push(Version { base, parts: seen });
        }
        let card = self
            .versions
            .last()
            .map(|version| version.base.card.clone());
        let own: Vec<AccountId> = open.iter().map(|(part, ..)| part.account).collect();
        let of: Vec<ContactGroupId> = open
            .iter()
            .flat_map(|(part, ..)| part.groups.clone())
            .collect();
        let form = Form {
            form: self.number,
            version: self.version(),
            state,
            contact: Some(contact),
            card: card.unwrap_or_default(),
            place: None,
            places: places(open.iter().map(|(_, book, can)| (*book, *can))),
            groups: groups(store, &own, &of).await?,
            locked,
        };
        if state == FormState::Ready {
            self.shown = Some(form.clone());
        }
        Ok(form)
    }

    /// The number of the last version: the first is 0.
    fn version(&self) -> u64 {
        self.versions.len().saturating_sub(1) as u64
    }

    /// What saving it means, when the user typed `card` in this version.
    pub(super) async fn save(
        &self,
        store: &Store,
        accounts: &Accounts,
        (version, card, groups): (u64, &FormCard, &[ContactGroupId]),
        place: Option<ContactPlaceId>,
        now: Timestamp,
    ) -> Result<Written, StoreError> {
        if matches!(self.about, About::New(..)) {
            return self::added(store, accounts, card, groups, place, now).await;
        }
        let version = usize::try_from(version)
            .ok()
            .and_then(|version| self.versions.get(version));
        let Some(version) = version else {
            // Nobody saw such a version.
            return Ok(Written::Troubles(vec![Trouble::NoPlace]));
        };
        let plan = match version.base.plan(card) {
            Ok(plan) => plan,
            Err(troubles) => return Ok(Written::Troubles(troubles)),
        };
        let parts = self.by_now(store, accounts, version, &plan.wishes).await?;
        let mut changes = Vec::new();
        for (part, wish) in parts.iter().zip(plan.wishes) {
            if !wish.is_empty() {
                let work = ContactWork::Change {
                    id: part.member.id.clone(),
                    wish: Box::new(wish),
                };
                let place = &part.member.place;
                changes.push(change(part.account, place, work, part.kept.clone(), now));
            }
        }
        for (group, _) in self::groups(store, &version.accounts(), &[]).await? {
            let (mut join, mut leave) = (Vec::new(), Vec::new());
            for part in parts.iter().filter(|part| part.account == group.account) {
                match (part.groups.contains(&group.id), groups.contains(&group.id)) {
                    (false, true) => join.push(part.member.clone()),
                    (true, false) => leave.push(part.member.clone()),
                    _ => {}
                }
            }
            let Some(first) = join.first().or(leave.first()) else {
                continue;
            };
            let Some(open) = store.open_contact_group(group.id).await? else {
                continue;
            };
            let place = open.place.clone().unwrap_or_else(|| first.place.clone());
            // A group of an address book holds only those who are in it.
            join.retain(|one| can_hold(&open, one));
            leave.retain(|one| can_hold(&open, one));
            if join.is_empty() && leave.is_empty() {
                continue;
            }
            let work = ContactWork::ChangeMembers {
                group: open.key,
                join,
                leave,
            };
            changes.push(change(group.account, &place, work, None, now));
        }
        Ok(Written::Changes(changes))
    }

    /// The contacts of a version by the ids they have now: somebody new gets one from the server while the form is open, and a server can
    /// give another one. Where somebody else changed what is wished at the same time, it stays with the old one, so that the user is asked.
    async fn by_now(
        &self,
        store: &Store,
        accounts: &Accounts,
        version: &Version,
        wishes: &[ContactWish],
    ) -> Result<Vec<Seen>, StoreError> {
        let mut parts = version.parts.clone();
        let Some(contact) = self.contact() else {
            return Ok(parts);
        };
        let now = store.open_person(contact).await?;
        for ((seen, own), wish) in parts.iter_mut().zip(&version.base.own).zip(wishes) {
            let Some(there) = now.iter().find(|part| part.id == seen.contact) else {
                continue;
            };
            let Some(book) = accounts.book(there.place) else {
                continue;
            };
            let is_new = seen.kept.is_none();
            let different = own.card.differences(&there.record.card);
            let is_in_the_way = wish.fields().iter().any(|field| different.contains(field));
            if there.record.id != seen.member.id && (is_new || !is_in_the_way) {
                seen.member = member(book, there);
                seen.kept.clone_from(&there.kept);
            }
        }
        Ok(parts)
    }

    /// Who the last version was about.
    pub(super) fn contact(&self) -> Option<ContactId> {
        match self.about {
            About::There(contact) => Some(contact),
            About::New(..) => None,
        }
    }
}

impl Version {
    fn accounts(&self) -> Vec<AccountId> {
        self.parts.iter().map(|part| part.account).collect()
    }
}

fn places<'a>(books: impl Iterator<Item = (&'a Book, ContactAbilities)>) -> Vec<FormPlace> {
    let place = |(book, can): (&Book, ContactAbilities)| FormPlace {
        place: book.place.clone(),
        can,
    };
    books.map(place).collect()
}

/// Somebody new in an address book.
async fn added(
    store: &Store,
    accounts: &Accounts,
    card: &FormCard,
    groups: &[ContactGroupId],
    place: Option<ContactPlaceId>,
    now: Timestamp,
) -> Result<Written, StoreError> {
    let books = accounts.open_books(None);
    let Some((book, can)) = place.and_then(|place| {
        let mut books = books.into_iter();
        books.find(|(book, _)| book.place.id == place)
    }) else {
        return Ok(Written::Troubles(vec![Trouble::NoPlace]));
    };
    let mut keys = Vec::new();
    for group in groups {
        if let Some(open) = store.open_contact_group(*group).await?
            && open.group.account == book.place.account
            && open
                .place
                .as_ref()
                .is_none_or(|place| *place == book.remote)
        {
            keys.push(open.key);
        }
    }
    Ok(match made(book, can, card, keys, now) {
        Ok(change) => Written::Changes(vec![change]),
        Err(troubles) => Written::Troubles(troubles),
    })
}

/// The change that makes somebody who says this, or what of it the account can't keep.
pub(super) fn made(
    book: &Book,
    can: ContactAbilities,
    card: &FormCard,
    groups: Vec<GroupKey>,
    now: Timestamp,
) -> Result<NewItemChange, Vec<Trouble>> {
    let plan = Base::new(vec![Own::new(can)], None).plan(card)?;
    let wish = plan.wishes.into_iter().next().unwrap_or_default();
    let work = ContactWork::Create {
        key: NewItemKey::random(now),
        card: Box::new(ContactCard::default().with(&wish)),
        groups,
    };
    Ok(change(book.place.account, &book.remote, work, None, now))
}
