//! What is stored of contacts comes back as it was, or is refused.

use proptest::prelude::*;
use serde_json::{Value, json};

use crate::*;

fn id(text: &str) -> RemoteId {
    text.parse().unwrap()
}

fn card() -> ContactCard {
    let custom = ContactLabel::Custom("Boat".to_owned());
    ContactCard {
        name: PersonName {
            given: "Lena".to_owned(),
            middle: "M.".to_owned(),
            family: "Fischer".to_owned(),
            prefix: "Dr.".to_owned(),
            suffix: "Jr.".to_owned(),
        },
        nickname: "Leni".to_owned(),
        company: "Example Ltd".to_owned(),
        department: "Design".to_owned(),
        job_title: "Lead".to_owned(),
        emails: vec![ContactEmail {
            address: "lena@example.com".to_owned(),
            label: ContactLabel::Work,
            is_preferred: true,
        }],
        phones: vec![ContactPhone {
            number: "+49 30 555".to_owned(),
            label: custom.clone(),
            is_preferred: false,
        }],
        addresses: vec![ContactPostal {
            po_box: "7".to_owned(),
            extended: "2nd floor".to_owned(),
            street: "Lindenweg 4\nBack".to_owned(),
            city: "Hamburg".to_owned(),
            region: "HH".to_owned(),
            code: "20095".to_owned(),
            country: "Germany".to_owned(),
            label: ContactLabel::Home,
        }],
        pages: vec![ContactPage {
            address: "https://example.com".to_owned(),
            label: ContactLabel::Other,
        }],
        chats: vec![ContactChat {
            address: "lena".to_owned(),
            service: "xmpp".to_owned(),
            label: custom,
        }],
        birthday: ContactDay::Day(Birthday::new(None, 2, 29).unwrap()),
        notes: "a\nb".to_owned(),
    }
}

fn record() -> ContactRecord {
    ContactRecord {
        id: id("people/c1"),
        uid: Some("uid 1".to_owned()),
        shown_name: "Lena".to_owned(),
        card: card(),
        groups: vec![
            GroupKey::Item(id("contactGroups/1")),
            GroupKey::Name("Board".to_owned()),
        ],
        is_favourite: true,
        in_part: vec![ContactField::Emails, ContactField::Notes],
        more: vec![ContactMore {
            field: ContactField::Company,
            text: "Second Ltd".to_owned(),
        }],
        written_at: Some(Timestamp::from_unix_millis(5)),
    }
}

fn calls() -> Vec<ContactCall> {
    let at = Timestamp::from_unix_millis(11);
    let key = NewItemKey::from_stored("00000000000000000000000000000001", at).unwrap();
    let group = GroupKey::Item(id("g1"));
    let people = vec![Member {
        place: id("book"),
        id: id("c1"),
        uid: None,
    }];
    let works = vec![
        ContactWork::Create {
            key,
            card: Box::new(card()),
            groups: vec![group.clone()],
        },
        ContactWork::Change {
            id: id("c1"),
            wish: Box::new(ContactWish {
                // To take a birthday away is not the same as to leave it.
                birthday: Some(ContactDay::Unsaid),
                notes: Some(String::new()),
                ..ContactWish::default()
            }),
        },
        ContactWork::Delete { id: id("c1") },
        ContactWork::Favourite {
            id: id("c1"),
            is_favourite: true,
        },
        ContactWork::CreateGroup {
            key,
            name: "Board".to_owned(),
            members: people.clone(),
        },
        ContactWork::RenameGroup {
            group: group.clone(),
            from: "Board".to_owned(),
            to: "Council".to_owned(),
            members: people.clone(),
        },
        ContactWork::DeleteGroup {
            group: group.clone(),
            members: people.clone(),
        },
        ContactWork::ChangeMembers {
            group,
            join: people.clone(),
            leave: people,
        },
    ];
    let place = id("book");
    let call = |work| ContactCall {
        place: place.clone(),
        work,
        at,
    };
    works.into_iter().map(call).collect()
}

#[test]
fn all_of_it_comes_back() {
    for card in [
        card(),
        ContactCard {
            birthday: ContactDay::Words("around 1800".to_owned()),
            ..card()
        },
        ContactCard {
            birthday: ContactDay::Day(Birthday::new(Some(1984), 2, 2).unwrap()),
            ..card()
        },
        ContactCard::default(),
    ] {
        let record = ContactRecord { card, ..record() };
        let stored = record.to_stored().unwrap();
        assert_eq!(ContactRecord::from_stored(&stored), Ok(record));
    }
    let group = GroupRecord {
        id: id("g1"),
        name: "Board".to_owned(),
        members: Some(vec![
            GroupMember::Contact("uid 1".to_owned()),
            GroupMember::Address("sam@example.com".to_owned()),
            GroupMember::Unknown,
        ]),
    };
    let stored = group.to_stored().unwrap();
    assert_eq!(GroupRecord::from_stored(&stored), Ok(group));
    let place = ContactPlaceRecord {
        id: id("book"),
        name: "Friends".to_owned(),
        is_main: true,
        rights: ContactRights {
            add: true,
            change: false,
            delete: true,
        },
    };
    let stored = place.to_stored().unwrap();
    assert_eq!(ContactPlaceRecord::from_stored(&stored), Ok(place));
    for call in calls() {
        let stored = call.to_stored().unwrap();
        assert_eq!(ContactCall::from_stored(&stored), Ok(call), "{stored}");
    }
}

#[test]
fn what_has_rules_is_checked_again() {
    let stored: Value = serde_json::from_str(&record().to_stored().unwrap()).unwrap();
    for (pointer, value) in [
        ("/form", json!(99)),
        ("/what", json!("event")),
        ("/value/id", json!("a b")),
        ("/value/card/birthday/day", json!("--02-30")),
        ("/value/card/birthday/day", json!("lena")),
        ("/value/card/emails/0/label", json!("boat")),
        ("/value/in_part/0", json!("shoes")),
    ] {
        let mut stored = stored.clone();
        *stored.pointer_mut(pointer).expect(pointer) = value;
        let error = ContactRecord::from_stored(&stored.to_string()).expect_err(pointer);
        assert!(!format!("{error} {error:?}").contains("lena"));
    }
}

/// What older versions left on disk: these texts may only change together with the form's number.
#[test]
fn the_words_on_disk_stay() {
    let text = r#"{"form":1,"what":"contact call","value":{"place":"book","work":{"change":{"id":"c1","wish":{"name":null,"nickname":null,"company":null,"department":null,"job_title":null,"emails":null,"phones":null,"addresses":null,"pages":null,"chats":null,"birthday":null,"notes":""}}},"at":11}}"#;
    let mut call = calls().remove(1);
    if let ContactWork::Change { wish, .. } = &mut call.work {
        wish.birthday = None;
    }
    assert_eq!(call.to_stored().unwrap(), text);
}

proptest! {
    #[test]
    fn any_text_is_an_answer_or_an_error(at in 0_usize..4_000, with in any::<u8>(), text in ".*") {
        let _ = ContactCall::from_stored(&text);
        let mut stored = record().to_stored().unwrap().into_bytes();
        let at = at % stored.len();
        stored[at] = with;
        if let Ok(text) = String::from_utf8(stored)
            && let Ok(record) = ContactRecord::from_stored(&text)
        {
            let again = record.to_stored().unwrap();
            prop_assert_eq!(ContactRecord::from_stored(&again), Ok(record));
        }
    }
}
