//! What only one of the three does.

use my_mail_dav::fake::Manner;
use my_mail_model::{
    Birthday, ContactDay, ContactEmail, ContactField, ContactLabel, ContactNews, ContactOutcome,
    ContactPostal, ContactWish, ContactWork, GroupKey, GroupMember, NewItemKey, Timestamp,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::contacts::{Attempt, ContactRefusal};
use serde_json::json;

use crate::graph::MAIN_FOLDER;
use crate::world::{Fake, Mishap, World, at, done};
use crate::{create, mobile};

fn emails(all: &[(&str, ContactLabel, bool)]) -> ContactWish {
    let emails = all
        .iter()
        .map(|(address, label, is_preferred)| ContactEmail {
            address: (*address).to_owned(),
            label: label.clone(),
            is_preferred: *is_preferred,
        });
    ContactWish {
        emails: Some(emails.collect()),
        ..ContactWish::default()
    }
}

fn group(name: &str, members: Vec<my_mail_model::Member>) -> ContactWork {
    ContactWork::CreateGroup {
        key: NewItemKey::random(at(0)),
        name: name.to_owned(),
        members,
    }
}

// ----- Microsoft -----

#[tokio::test]
async fn outlook_refuses_what_it_would_lose() {
    let mut world = World::microsoft().await;
    let lena = world.put_lena();
    world.read().await;
    let other = || ContactLabel::Other;
    let four = [
        "a@example.com",
        "b@example.com",
        "c@example.com",
        "d@example.com",
    ];
    let four: Vec<_> = four.iter().map(|one| (*one, other(), false)).collect();
    let (field, most) = (ContactField::Emails, 3);
    for (wish, refusal) in [
        (
            emails(&[("a@example.com", ContactLabel::Work, false)]),
            ContactRefusal::Unsupported(field),
        ),
        (emails(&four), ContactRefusal::TooMany { field, most }),
        (
            emails(&[("no address", other(), false)]),
            ContactRefusal::NotAnAddress,
        ),
    ] {
        let error = world.change(&lena, wish).await.unwrap_err();
        assert_eq!(error.refusal(), Some(refusal));
    }
    for work in [
        group("Board", Vec::new()),
        ContactWork::Favourite {
            id: lena.clone(),
            is_favourite: true,
        },
    ] {
        let error = world.act(work).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }
    assert_eq!(world.writes(), 0);

    // What is kept by something near it is said.
    let wish = emails(&[
        ("b@example.com", other(), false),
        ("a@example.com", other(), true),
    ]);
    assert!(done(world.change(&lena, wish).await.unwrap()).is_as_wished);
    assert_eq!(
        world.card("Lena Fischer").emails[0].address,
        "a@example.com"
    );
    let mut address = ContactPostal {
        po_box: "PO 7".to_owned(),
        extended: String::new(),
        street: "Lindenweg 4".to_owned(),
        city: "Hamburg".to_owned(),
        region: String::new(),
        code: "20095".to_owned(),
        country: String::new(),
        label: ContactLabel::Home,
    };
    let wish = |address: &ContactPostal| ContactWish {
        addresses: Some(vec![address.clone()]),
        ..ContactWish::default()
    };
    let saved = done(world.change(&lena, wish(&address)).await.unwrap());
    assert!(!saved.is_as_wished);
    address.street = "PO 7\nLindenweg 4".to_owned();
    address.po_box = String::new();
    assert_eq!(world.card("Lena Fischer").addresses, [address]);
}

#[tokio::test]
async fn a_new_name_is_the_one_outlook_shows() {
    let mut world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let boss = json!({"displayName": "The boss", "givenName": "Lena", "surname": "Fischer"});
    fake.mailbox().contacts().put(MAIN_FOLDER, &boss);
    world.read().await;
    let record = world.shelf.record("The boss").clone();
    let mut name = record.card.name;
    name.given = "Leni".to_owned();
    let wish = ContactWish {
        name: Some(name),
        ..ContactWish::default()
    };
    done(world.change(&record.id, wish).await.unwrap());
    world.shelf.record("Leni Fischer");
}

#[tokio::test]
async fn folders_are_places_and_who_moved_to_another_is_not_gone() {
    let mut world = World::microsoft().await;
    let empty = world.client.round(&world.place, None).await.unwrap();
    assert!(empty.is_full && empty.news.is_empty());
    // An empty folder has no id; the next round looks again.
    world.cursor = Some(empty.cursor);
    let lena = world.put_lena();
    world.put_sam();
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    fake.mailbox()
        .contacts()
        .add_folder("friends", "Friends", MAIN_FOLDER);
    let list = world.client.places(&[]).await.unwrap();
    let names: Vec<_> = list.places.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["", "Friends"]);
    world.place = "friends".parse().unwrap();
    done(world.act(create(Vec::new())).await.unwrap());
    let mia = world.shelf.record("Mia Keller").id.clone();
    world.cursor = None;
    world.read().await;
    assert_eq!(world.shelf.contacts.len(), 1);

    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    fake.mailbox().contacts().move_to(mia.as_str(), MAIN_FOLDER);
    let member = world.member("Mia Keller");
    let saved = done(world.act(group("Board", vec![member])).await.unwrap());
    assert!(saved.is_as_wished && saved.missing.is_empty());
    done(
        world
            .change(&mia, mobile("+49 170 555 0111"))
            .await
            .unwrap(),
    );
    done(world.act(ContactWork::Delete { id: mia }).await.unwrap());
    assert_eq!(world.count(), 2);
    world.place = "main".parse().unwrap();
    world.cursor = None;
    world.shelf = crate::world::Shelf::default();
    world.read().await;
    assert!(world.shelf.contacts.contains_key(lena.as_str()));
}

#[tokio::test]
async fn the_directory_of_an_organisation_is_searched() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    fake.mailbox().directory().push(json!({
        "displayName": "Lena Fischer", "givenName": "Lena", "surname": "Fischer", "mail": "lena@example.com",
    }));
    let found = world.client.search_directory("Lena").await.unwrap();
    assert_eq!(found.people[0].name, "Lena Fischer");
    assert_eq!(found.people[0].card.emails[0].address, "lena@example.com");
    // It can be saved as it is.
    let mut world = world;
    let work = ContactWork::Create {
        key: NewItemKey::random(at(0)),
        card: Box::new(found.people[0].card.clone()),
        groups: Vec::new(),
    };
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
}

// ----- Google -----

#[tokio::test]
async fn nobody_makes_a_contact_twice_while_google_does_not_show_it() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    fake.delay_new_people();
    world.next_write(Mishap::LostAnswer);
    let work = create(Vec::new());
    let error = world.send(&work, None, Attempt::First).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let now = Timestamp::from_unix_millis(jiff::Timestamp::now().as_millisecond());
    let again = Attempt::Again { last: now };
    let error = world.send(&work, None, again).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert!(error.retry_after().unwrap().as_secs() > 500);
    assert_eq!(world.count(), 1);
    fake.show_delayed();
    done(world.send(&work, None, again).await.unwrap());
    assert_eq!(world.count(), 1);
}

#[tokio::test]
async fn googles_favourites_are_kept_there() {
    let mut world = World::google().await;
    let lena = world.put_lena();
    world.read().await;
    for is_favourite in [true, false] {
        let work = ContactWork::Favourite {
            id: lena.clone(),
            is_favourite,
        };
        done(world.act(work).await.unwrap());
        assert_eq!(
            world.shelf.record("Lena Fischer").is_favourite,
            is_favourite
        );
        let read = world.client.contact(&world.place, &lena).await.unwrap();
        assert!(
            matches!(read, ContactNews::Contact(one) if one.contact.is_favourite == is_favourite)
        );
    }
    world.delete_elsewhere(&lena);
    let work = ContactWork::Favourite {
        id: lena,
        is_favourite: true,
    };
    assert_eq!(world.act(work).await.unwrap(), ContactOutcome::Gone);
}

#[tokio::test]
async fn googles_directory_gives_more_than_an_address() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    fake.add_to_directory(&json!({
        "names": [{"displayName": "Lena Fischer", "givenName": "Lena", "familyName": "Fischer"}],
        "emailAddresses": [{"value": "lena@example.com"}],
        "organizations": [{"title": "Designer"}],
    }));
    fake.grant(&[
        "https://www.googleapis.com/auth/contacts",
        "https://www.googleapis.com/auth/directory.readonly",
    ]);
    let found = world.client.search_directory("lena").await.unwrap();
    assert_eq!(found.people[0].card.job_title, "Designer");
}

#[tokio::test]
async fn a_group_renamed_elsewhere_is_asked_about() {
    let mut world = World::google().await;
    done(world.act(group("Board", Vec::new())).await.unwrap());
    let key = world.shelf.key("Board");
    let rename = |from: &str, to: &str| ContactWork::RenameGroup {
        group: key.clone(),
        from: from.to_owned(),
        to: to.to_owned(),
        members: Vec::new(),
    };
    done(world.act(rename("Board", "Council")).await.unwrap());
    let outcome = world.act(rename("Board", "Team")).await.unwrap();
    assert!(matches!(outcome, ContactOutcome::ChangedElsewhere { .. }));
    assert_eq!(world.shelf.members("Council"), Some(Vec::new()));
    // It has the name already.
    done(world.act(rename("Board", "Council")).await.unwrap());
}

// ----- Servers of files -----

async fn server() -> World {
    World::dav("a server", Manner::default()).await
}

#[tokio::test]
async fn a_birthday_without_its_year_is_kept_where_it_can_be() {
    let mut world = server().await;
    let lena = world.put_lena();
    world.read().await;
    for day in [
        ContactDay::Day(Birthday::new(None, 2, 29).unwrap()),
        ContactDay::Words("in spring".to_owned()),
        ContactDay::Unsaid,
    ] {
        let wish = ContactWish {
            birthday: Some(day.clone()),
            ..ContactWish::default()
        };
        assert!(done(world.change(&lena, wish).await.unwrap()).is_as_wished);
        assert_eq!(world.card("Lena Fischer").birthday, day);
    }
}

#[tokio::test]
async fn groups_that_are_names_and_groups_that_are_cards_stand_side_by_side() {
    let mut world = server().await;
    world.put_lena();
    world.put_sam();
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g\r\nN:Board\r\nFN:Board\r\nX-ADDRESSBOOKSERVER-KIND:group\r\n\
                X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:lena-uid\r\nX-ADDRESSBOOKSERVER-MEMBER:mailto:mia@example.com\r\n\
                END:VCARD\r\n";
    fake.put("people", "board.vcf", text);
    world.read().await;
    assert_eq!(world.shelf.contacts.len(), 2);
    let sam = world.member("Sam Weber");
    let name = GroupKey::Name("Friends".to_owned());
    for group in [world.shelf.key("Board"), name] {
        let work = ContactWork::ChangeMembers {
            group,
            join: vec![sam.clone()],
            leave: Vec::new(),
        };
        done(world.act(work).await.unwrap());
    }
    world.read().await;
    let board = world.shelf.groups.values().next().unwrap();
    // Whom my-mail cannot show as a contact stays in it.
    assert_eq!(
        board.members.as_deref().unwrap(),
        [
            GroupMember::Contact("lena-uid".to_owned()),
            GroupMember::Address("mia@example.com".to_owned()),
            GroupMember::Contact("sam-uid".to_owned()),
        ]
    );
    let friends = Some(vec!["Sam Weber".to_owned()]);
    assert_eq!(world.shelf.members("Friends"), friends);
}

#[tokio::test]
async fn hundreds_of_cards_come_in_portions_and_one_that_cannot_be_read_is_named() {
    let mut world = server().await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    for number in 0..250 {
        let text = format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{number}\r\nN:;P{number};;;\r\nFN:P{number}\r\nEND:VCARD\r\n"
        );
        fake.put("people", &format!("{number:03}.vcf"), text);
    }
    fake.put("people", "bad.vcf", "nothing of the kind");
    let rounds = world.read().await;
    assert_eq!(rounds.len(), 2);
    assert!(
        rounds
            .iter()
            .all(|round| round.is_full && round.unnamed == 0)
    );
    assert_eq!(world.shelf.contacts.len(), 250);
    let bad = |news: &ContactNews| matches!(news, ContactNews::Unreadable(id) if id.as_str().ends_with("/bad.vcf"));
    assert!(rounds.iter().any(|round| round.news.iter().any(bad)));
}
