//! A whole address book as cards: the same at each of the three, and what of each is named as missing.

use my_mail_ical::{Contact, Member as CardMember};
use my_mail_provider::ErrorKind;
use my_mail_provider::contacts::{ContactLoss, SavedContact};
use serde_json::json;

use crate::graph::MAIN_FOLDER;
use crate::world::*;

struct Copy {
    contacts: Vec<SavedContact>,
    unreadable: usize,
    losses: Vec<ContactLoss>,
}

async fn saved(world: &World) -> Copy {
    let mut reading = world.client.read_whole(&world.place);
    let mut copy = Copy {
        contacts: Vec::new(),
        unreadable: 0,
        losses: Vec::new(),
    };
    while let Some(some) = reading.next().await.unwrap() {
        copy.contacts.extend(some.contacts);
        copy.unreadable += some.unreadable;
        copy.losses.extend(some.losses);
    }
    copy.contacts
        .sort_by(|one, other| one.name.cmp(&other.name));
    copy
}

/// The cards, read again from one file.
fn file(copy: &Copy) -> Vec<Contact> {
    let text: String = copy.contacts.iter().map(|one| one.card.to_text()).collect();
    let read = Contact::read_all(text.as_bytes()).unwrap();
    assert_eq!(read.len(), copy.contacts.len());
    read
}

#[tokio::test]
async fn an_address_book_is_the_same_in_a_file() {
    for world in World::all().await {
        let name = world.name;
        world.put_lena();
        world.put_sam();
        let copy = saved(&world).await;
        assert_eq!(copy.unreadable, 0, "{name}");
        assert_eq!(world.writes(), 0, "{name}");
        let lost = match &world.fake {
            Fake::Dav(_) => vec![],
            Fake::Microsoft(_) => vec![ContactLoss::Pictures],
            Fake::Google(_) => vec![
                ContactLoss::Pictures,
                ContactLoss::Detail("fileAses".to_owned()),
            ],
        };
        assert_eq!(copy.losses, lost, "{name}");
        for one in &copy.contacts {
            assert_eq!(one.losses, [], "{name}");
        }
        let cards = file(&copy);
        let [lena, sam] = &cards[..] else {
            panic!("{name}");
        };
        assert_eq!(lena.full_name(), "Lena Fischer", "{name}");
        assert_eq!(lena.name().family, "Fischer", "{name}");
        assert_eq!(lena.company().0, "Example Ltd", "{name}");
        assert_eq!(lena.title(), "Designer", "{name}");
        assert_eq!(lena.emails()[0].address, "lena@example.com", "{name}");
        assert_eq!(lena.phones()[0].number, "+49 170 555 0142", "{name}");
        assert_eq!(lena.note(), "Prefers mornings", "{name}");
        assert!(lena.to_text().contains("Tom"), "{name}: the spouse");
        assert_eq!(sam.full_name(), "Sam Weber", "{name}");
        assert_ne!(lena.uid(), sam.uid(), "{name}");
        // Another copy has the same names for them.
        let again = file(&saved(&world).await);
        assert_eq!(again[0].uid(), lena.uid(), "{name}");
    }
}

#[tokio::test]
async fn what_microsoft_says_more_is_written_or_named() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let contact = json!({
        "displayName": "Mia Keller", "givenName": "Mia", "surname": "Keller", "fileAs": "Keller, Mia",
        "yomiGivenName": "みあ", "manager": "Ben; Ltd", "children": ["Ida", "Max"], "profession": "Baker",
        "officeLocation": "Room 4", "categories": ["Rowing"], "birthday": "1990-02-03T11:59:00Z",
    });
    fake.mailbox().contacts().put(MAIN_FOLDER, &contact);
    let copy = saved(&world).await;
    let lost = [ContactLoss::Detail("officeLocation".to_owned())];
    assert_eq!(copy.contacts[0].losses, lost);
    let card = file(&copy).remove(0);
    assert_eq!(card.categories(), ["Rowing"]);
    assert!(card.birthday().is_some());
    let text = card.to_text();
    for line in [
        "SORT-STRING:Keller\\, Mia\r\n",
        "X-PHONETIC-FIRST-NAME:みあ\r\n",
        ".X-ABRELATEDNAMES:Ben\\; Ltd\r\n",
        ".X-ABRELATEDNAMES:Ida\r\n",
        ".X-ABRELATEDNAMES:Max\r\n",
        ".X-ABLabel:_$!<Child>!$_\r\n",
        "ROLE:Baker\r\n",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
}

#[tokio::test]
async fn what_google_says_more_is_written_or_named() {
    let world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let person = json!({
        "names": [{"givenName": "Mia", "familyName": "Keller"}],
        "organizations": [{"name": "Example Ltd"}, {"name": "Second Ltd"}],
        "events": [
            {"date": {"year": 2015, "month": 6, "day": 7}, "type": "anniversary"},
            {"date": {"month": 9, "day": 1}, "type": "Moved in"},
        ],
        "userDefined": [{"key": "Shoe size", "value": "39"}],
        "sipAddresses": [{"value": "sip:mia@example.com", "type": "work"}],
        "calendarUrls": [{"url": "https://example.com/mia.ics", "type": "home"}],
    });
    fake.put_person("people/cmia", &person);
    let copy = saved(&world).await;
    let lost = [
        ContactLoss::OwnField("Shoe size".to_owned()),
        ContactLoss::Detail("calendarUrls".to_owned()),
        ContactLoss::Detail("sipAddresses".to_owned()),
    ];
    assert_eq!(copy.contacts[0].losses, lost);
    assert!(!format!("{:?}", copy.contacts[0].losses).contains("Shoe"));
    let card = file(&copy).remove(0);
    assert_eq!(card.company().0, "Example Ltd");
    assert_eq!(
        card.other_companies(),
        [("Second Ltd".to_owned(), String::new())]
    );
    assert!(card.anniversary().is_some());
    let text = card.to_text();
    assert!(text.contains(".X-ABDATE:--09-01\r\n"), "{text}");
    assert!(text.contains(".X-ABLabel:Moved in\r\n"), "{text}");
}

/// Cards of a server are given as they are, and groups with them.
#[tokio::test]
async fn cards_of_a_server_stay_as_they_are() {
    for world in World::all().await {
        let Fake::Dav(fake) = &world.fake else {
            continue;
        };
        world.put_lena();
        let group = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g-uid\r\nFN:Rowing\r\nN:Rowing;;;;\r\nX-OWN:kept\r\n\
             X-ADDRESSBOOKSERVER-KIND:group\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:lena-uid\r\nEND:VCARD\r\n";
        fake.put("people", "rowing.vcf", group);
        fake.put("people", "odd.vcf", "no card");
        let copy = saved(&world).await;
        assert_eq!((copy.contacts.len(), copy.unreadable), (2, 1));
        let cards = file(&copy);
        assert!(cards[1].is_group() && cards[1].to_text().contains("X-OWN:kept"));
        let members: Vec<CardMember> = cards[1].members();
        assert_eq!(members.len(), 1);
    }
}

#[tokio::test]
async fn an_error_loses_nothing() {
    for world in World::all().await {
        world.put_lena();
        let gone = match &world.fake {
            Fake::Microsoft(_) => "f-gone",
            Fake::Google(_) => continue,
            Fake::Dav(_) => "https://dav.example.org/addressbooks/ann@example.org/gone/",
        };
        let mut reading = world.client.read_whole(&gone.parse().unwrap());
        let error = reading.next().await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::NotFound, "{}", world.name);
    }
}
