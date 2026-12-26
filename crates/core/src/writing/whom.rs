//! Whom to write to, while a name or an address is being typed: contacts and groups first, by how often and how lately one wrote to them,
//! then people who are only known from mail (DESIGN §3.38). Nobody is there twice, and nobody who gets the mail already.
//!
//! Only this computer is asked, so it works without a connection. The directory of an organisation is named beside it, and searched when the
//! user presses that line ([`ContactsCommand::AskDirectory`](crate::ContactsCommand::AskDirectory)).

use my_mail_compose::{AddressKey, Recipient, RecipientGroup, RecipientList};
use my_mail_model::{AccountId, ContactGroupId, EmailAddress};
use my_mail_store::{Store, StoreError, SuggestedContact};

use super::people::People;
use super::view::{Candidate, SuggestedGroup, Suggestion, Whom};
use crate::contacts::{self, GroupAddress, marks};

/// How many are offered (DESIGN §3.2).
pub(super) const OFFERED: usize = 6;

/// Whom `text` may mean, without those in `there`. When the contacts can't be read, the people of the mail are offered all the same.
pub(super) async fn look(
    store: &Store,
    people: Option<&People>,
    order: &[AccountId],
    text: &str,
    there: &[&RecipientList],
) -> Whom {
    let whom = in_contacts(store, people, order, text, there).await;
    let mut whom = whom.unwrap_or_else(|error| {
        tracing::warn!(%error, "the contacts to write to cannot be read");
        Whom::default()
    });
    let mut offered: Vec<AddressKey> = whom.people().map(|one| one.person.key()).collect();
    if let Some(people) = people {
        // As many as there are contacts may be the same people.
        for known in people.find(text, there, OFFERED + offered.len()) {
            let key = known.person.key();
            if !offered.contains(&key) {
                offered.push(key);
                whom.candidates.push(Candidate::Person(known));
            }
        }
    }
    whom.candidates.truncate(OFFERED);
    whom
}

async fn in_contacts(
    store: &Store,
    people: Option<&People>,
    order: &[AccountId],
    text: &str,
    there: &[&RecipientList],
) -> Result<Whom, StoreError> {
    let is_there = |key: &AddressKey| there.iter().any(|list| list.contains(key));
    let has_group = |id: ContactGroupId| {
        let mut groups = there.iter().flat_map(|list| list.groups());
        groups.any(|(_, group)| group.id() == id)
    };
    let written = people.map(People::written).unwrap_or_default();
    // Those who are there already may be the best of all.
    let entries: usize = there.iter().map(|list| list.recipients().count()).sum();
    let most = OFFERED + entries.min(MOST_THERE);
    let found = contacts::suggest(store, text, written, order, most).await?;
    let mut candidates = Vec::new();
    // The other addresses of the same people, after everybody has their row.
    let mut further = Vec::new();
    let mut offered: Vec<AddressKey> = Vec::new();
    for contact in found.contacts {
        match contact {
            SuggestedContact::Person {
                name, addresses, ..
            } => {
                let mut all: Vec<_> = addresses
                    .iter()
                    .filter_map(|address| person(&name, address, text))
                    .collect();
                // The address that was typed goes before the one written to most.
                all.sort_by_key(|one| one.address_marks.is_empty());
                let mut gets_it = false;
                let mut left = Vec::new();
                for one in all {
                    let key = one.person.key();
                    if is_there(&key) {
                        gets_it = true;
                    } else if !offered.contains(&key) {
                        offered.push(key);
                        left.push(Candidate::Person(one));
                    }
                }
                let mut left = left.into_iter();
                if !gets_it {
                    candidates.extend(left.next());
                }
                further.extend(left);
            }
            SuggestedContact::Group {
                group,
                account,
                name,
                ..
            } => {
                // Reading who is in it costs, and there is room for so many only.
                if candidates.len() >= OFFERED || has_group(group) {
                    continue;
                }
                let Some(now) = contacts::people_of(store, group).await? else {
                    continue;
                };
                let now = RecipientGroup::new(group, &name, reached(now), []);
                if now.people().iter().any(|one| !is_there(&one.key())) {
                    candidates.push(Candidate::Group(SuggestedGroup {
                        name_marks: places(now.name().as_str(), text),
                        group: now,
                        account,
                    }));
                }
            }
        }
    }
    candidates.extend(further);
    // Whoever types as far as the `@` is writing an address: one that begins so goes before every name it could stand for.
    let typed = text.trim().to_lowercase();
    if typed.contains('@') {
        candidates.sort_by_key(|one| match one {
            Candidate::Person(one) => {
                let address = one.person.address().to_string().to_lowercase();
                !address.starts_with(&typed)
            }
            Candidate::Group(_) => true,
        });
    }
    Ok(Whom {
        candidates,
        directories: found.directories,
    })
}

/// More of those who get the mail already are not counted: the list is asked of the store with every letter.
const MOST_THERE: usize = 50;

/// The groups of a field as they are now. One that is gone, or can't be read, keeps the people it had.
pub(super) async fn renew(store: &Store, list: &mut RecipientList) -> bool {
    let groups: Vec<RecipientGroup> = list.groups().map(|(_, group)| group.clone()).collect();
    let mut is_new = false;
    for group in groups {
        let now = async {
            let Some(open) = store.open_contact_group(group.id()).await? else {
                return Ok(None);
            };
            let people = contacts::people_of(store, group.id()).await?;
            Ok::<_, StoreError>(people.map(|people| (open.group.name, people)))
        };
        match now.await {
            Ok(Some((name, people))) => {
                is_new |= list.renew(&group.renewed(&name, reached(people)));
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "who is in a group cannot be read"),
        }
    }
    is_new
}

/// Those of a group who have an address mail can go to.
fn reached(people: Vec<GroupAddress>) -> Vec<Recipient> {
    let one = |one: GroupAddress| {
        let address = one.address.parse().ok()?;
        Some(Recipient::new(&one.name, address))
    };
    people.into_iter().filter_map(one).collect()
}

fn person(name: &str, address: &str, text: &str) -> Option<Suggestion> {
    let address: EmailAddress = address.parse().ok()?;
    let address_marks = places(&address.to_string(), text);
    let person = Recipient::new(name, address);
    Some(Suggestion {
        name_marks: places(person.name().as_str(), text),
        address_marks,
        person,
    })
}

/// Where what was typed stands, each as its start and its length.
fn places(text: &str, typed: &str) -> Vec<(usize, usize)> {
    let marks = marks(text, typed).into_iter();
    marks.map(|(from, to)| (from, to - from)).collect()
}
