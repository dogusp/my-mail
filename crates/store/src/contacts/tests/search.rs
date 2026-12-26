//! Who is found and suggested, compared with going through everybody one by one.

use std::collections::HashMap;
use std::sync::Arc;

use my_mail_model::{ContactId, ContactNews};

use super::super::search::{find, suggest};
use super::super::*;
use super::world::{Kind, Somebody, World, page};

const GIVEN: [&str; 5] = ["Ann", "Anna", "Ben", "Zoe", "Émile"];
const FAMILY: [&str; 4] = ["Lee", "Annis", "Berg", "Zola"];
const TYPED: [&str; 13] = [
    "a", "an", "ann", "ann l", "l ann", "z", "é", "emile", "p1", "p", "org", "zzz", " ",
];

/// Two accounts with everybody of [`GIVEN`] and [`FAMILY`], half of them in both, and some without an address.
async fn world() -> World {
    let mut world = World::new(&[Kind::Items, Kind::Names]).await;
    for number in 0..40 {
        let name = format!("{} {}", GIVEN[number % 5], FAMILY[number / 5 % 4]);
        let address = format!("p{}@example.org", number % 30);
        let addresses = [address.as_str()];
        let has_address = !number.is_multiple_of(7);
        let mut one = Somebody::new(0, &name, &addresses[..usize::from(has_address)]);
        one.notes = "zzz".to_owned();
        one.star = number < 20 && number.is_multiple_of(6);
        world.servers[number / 20].add(one);
    }
    world.sync().await;
    world.read_whole().await;
    let starred = world.everybody(1).await[3];
    world.store.set_star_here(starred, true).await.unwrap();
    world
}

/// Whether each word that was typed is the beginning of one of the text.
fn has(text: &str, typed: &str) -> bool {
    let text = my_mail_search::fold(text);
    let typed = my_mail_search::fold(typed);
    let mut typed = typed.split_whitespace().peekable();
    typed.peek().is_some()
        && typed.all(|word| {
            let mut parts = text.split(|letter: char| !letter.is_alphanumeric());
            parts.any(|part| part.starts_with(word))
        })
}

/// A person, whether it is a favourite, and how often one wrote to them.
type Expected = (ContactId, bool, u32);

async fn everybody(
    world: &World,
    typed: &str,
    written: &HashMap<String, u32>,
) -> [Vec<Expected>; 2] {
    let list = world
        .store
        .contact_list(ContactsOf::All, ContactOrder::FirstName, 0, 1_000);
    let (mut found, mut suggested) = (Vec::new(), Vec::new());
    for row in list.await.unwrap() {
        let parts = world.store.open_person(row.contact).await.unwrap();
        let said = |part: &OpenContact, notes: &str| {
            let addresses = part.record.card.emails.iter();
            let addresses: Vec<_> = addresses.map(|one| one.address.as_str()).collect();
            format!("{} {} {notes}", part.record.shown_name, addresses.join(" "))
        };
        if parts
            .iter()
            .any(|part| has(&said(part, &part.record.card.notes), typed))
        {
            found.push((row.contact, false, 0));
        }
        let mut meant = parts
            .iter()
            .filter(|part| has(&said(part, ""), typed) && !part.record.card.emails.is_empty());
        if meant.clone().next().is_some() {
            let emails = meant.clone().flat_map(|part| &part.record.card.emails);
            let most = emails.filter_map(|one| written.get(&one.address).copied());
            suggested.push((
                row.contact,
                meant.any(|part| part.is_star_here || part.record.is_favourite),
                most.max().unwrap_or(0),
            ));
        }
    }
    // The order of the names stays among equals.
    suggested
        .sort_by_key(|(_, is_favourite, written)| std::cmp::Reverse((*is_favourite, *written)));
    [found, suggested]
}

#[tokio::test]
async fn who_is_found_and_suggested_is_who_it_would_be_one_by_one() {
    let world = world().await;
    let some: HashMap<String, u32> = (0..30)
        .filter(|number| number % 3 > 0)
        .map(|number| (format!("p{number}@example.org"), number % 4))
        .collect();
    let mut was_cut = 0;
    for written in [HashMap::new(), some] {
        let written = Arc::new(written);
        for typed in TYPED {
            let [found, suggested] = everybody(&world, typed, &written).await;
            // Looked at one by one, and picked out of the index.
            for few in [0, 1_000] {
                for most in [0_u8, 1, 3, 8, 100] {
                    let written = Arc::clone(&written);
                    let answers = world.store.step(move |db| {
                        let found = find(db, typed, most.into(), few)?;
                        let suggested = suggest(db, typed, &written, most.into(), few)?;
                        Ok((found, suggested))
                    });
                    let (rows, answers) = answers.await.unwrap();
                    let when = format!("{typed:?}, {few}, {most}");
                    let rows: Vec<_> = rows.iter().map(|row| row.contact).collect();
                    let wanted = found.iter().map(|(contact, ..)| *contact);
                    let wanted: Vec<_> = wanted.take(most.into()).collect();
                    assert_eq!(rows, wanted, "found: {when}");
                    let answers: Vec<_> = answers
                        .iter()
                        .map(|one| match one {
                            SuggestedContact::Person {
                                contact,
                                is_favourite,
                                ..
                            } => (*contact, *is_favourite),
                            SuggestedContact::Group { .. } => panic!("there is no group"),
                        })
                        .collect();
                    let wanted = suggested.iter().map(|(contact, star, _)| (*contact, *star));
                    let wanted: Vec<_> = wanted.take(most.into()).collect();
                    was_cut += u32::from(wanted.len() < suggested.len());
                    assert_eq!(answers, wanted, "suggested: {when}");
                }
            }
        }
    }
    assert!(was_cut > 50, "only {was_cut}");
}

/// Numbers are found by any part and however they are written; a group stands among people by the one written to least.
#[tokio::test]
async fn numbers_and_groups_are_found_too() {
    let mut world = World::new(&[Kind::Names]).await;
    let server = &mut world.servers[0];
    let ann = server.add(Somebody::new(0, "Ann Lee", &["ann@example.org"]));
    let ben = server.add(Somebody::new(0, "Ben Lee", &["ben@example.org"]));
    server.add(Somebody::new(0, "Lena Berg", &["lena@example.org"]));
    server.regroup(&ann, "Lead", true, true);
    server.regroup(&ben, "Lead", true, true);
    world.sync().await;
    let ContactNews::Contact(mut stored) = world.servers[0].read(&ann) else {
        panic!("she is there")
    };
    stored.contact.card.phones = vec![my_mail_model::ContactPhone {
        number: "+49 (30) 12 34 56".to_owned(),
        label: my_mail_model::ContactLabel::Other,
        is_preferred: false,
    }];
    let place = world.store.contact_places().await.unwrap()[0].id;
    let news = page(
        vec![ContactNews::Contact(stored)],
        "d9".to_owned(),
        false,
        false,
    );
    let now = world.tick();
    let put = world.store.apply_contact_page(place, news, now);
    assert!(put.await.unwrap());
    for (typed, count) in [
        ("030 1234", 1),
        ("+49 30", 1),
        ("3456", 1),
        ("99", 0),
        ("49 31", 0),
    ] {
        let found = world
            .store
            .find_contacts(typed.to_owned(), 9)
            .await
            .unwrap();
        assert_eq!(found.len(), count, "{typed}");
    }
    for (wrote, wanted) in [
        ([5, 2, 3], ["Ann Lee", "Lena Berg", "Ben Lee", "Lead"]),
        ([5, 4, 3], ["Ann Lee", "Ben Lee", "Lead", "Lena Berg"]),
    ] {
        let written = ["ann", "ben", "lena"].into_iter().zip(wrote);
        let written = written.map(|(name, count)| (format!("{name}@example.org"), count));
        let written = Arc::new(written.collect());
        let suggested = world.store.suggest_contacts("le".to_owned(), written, 9);
        let names: Vec<_> = suggested
            .await
            .unwrap()
            .into_iter()
            .map(|one| match one {
                SuggestedContact::Person { name, .. } => name,
                SuggestedContact::Group {
                    name,
                    people,
                    account,
                    ..
                } => {
                    assert_eq!((people, account), (2, world.accounts[0]));
                    name
                }
            })
            .collect();
        assert_eq!(names, wanted);
    }
}
