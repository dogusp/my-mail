//! What a contact says twice, how a group is written, and what a server leaves out: nothing is lost in silence, and nothing is
//! said to be done that is not.

use my_mail_dav::fake::{Fault, Manner};
use my_mail_graph::{GraphClient, GraphEndpoint};
use my_mail_model::{
    AccountKind, ContactField, ContactLabel, ContactMore, ContactNews, ContactPage, ContactWish,
    ContactWork, GroupKey, GroupMember, Member, NewItemKey, RemoteId,
};
use my_mail_provider::contacts::{Attempt, ContactRefusal, ContactRound, Contacts, Cursor};
use serde_json::{Value, json};
use std::sync::Arc;
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use crate::graph::{FakeTokens, MAIN_FOLDER};
use crate::world::{Client, Fake, Mishap, World, at, done};
use crate::{create, mobile};

fn card(lines: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:x\r\n{lines}END:VCARD\r\n")
}

/// A server with this one card, read.
async fn with_card(lines: &str) -> (World, RemoteId) {
    let mut world = World::dav("a server", Manner::default()).await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.put("people", "x.vcf", card(lines));
    world.read().await;
    let id = world.shelf.contacts.values().next().unwrap();
    let id = id.contact.id.clone();
    (world, id)
}

async fn with_person(person: &Value) -> (World, RemoteId) {
    let mut world = World::google().await;
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    fake.put_person("people/c1", person);
    world.read().await;
    (world, "people/c1".parse().unwrap())
}

async fn in_outlook(contact: &Value) -> (World, RemoteId) {
    let mut world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let id = fake.mailbox().contacts().put(MAIN_FOLDER, contact);
    world.read().await;
    (world, id.parse().unwrap())
}

fn file(world: &World, name: &str) -> String {
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.text("people", name).unwrap()
}

fn outlooks_groups(world: &World, id: &RemoteId) -> Value {
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let mut mailbox = fake.mailbox();
    mailbox.contacts().property(id.as_str(), "categories")
}

fn more(field: ContactField, text: &str) -> ContactMore {
    let text = text.to_owned();
    ContactMore { field, text }
}

fn said(field: ContactField, text: &str) -> ContactWish {
    let text = Some(text.to_owned());
    let nothing = ContactWish::default();
    match field {
        ContactField::Notes => ContactWish {
            notes: text,
            ..nothing
        },
        ContactField::JobTitle => ContactWish {
            job_title: text,
            ..nothing
        },
        ContactField::Company => ContactWish {
            company: text,
            ..nothing
        },
        ContactField::Nickname => ContactWish {
            nickname: text,
            ..nothing
        },
        _ => unreachable!(),
    }
}

// ----- Said twice -----

const TWICE: &str = "N:;Lena;;;\r\nFN:Lena\r\nORG:A;B;C\r\nORG:Second;Dept\r\nTITLE:One\r\nTITLE:Two\r\nNOTE:first\r\n\
                     NOTE:second\r\nNICKNAME:Le,Ni\r\n";

#[tokio::test]
async fn what_a_card_says_twice_is_said_and_stays() {
    let others = [
        more(ContactField::Nickname, "Ni"),
        more(ContactField::Company, "Second, Dept"),
        more(ContactField::JobTitle, "Two"),
        more(ContactField::Notes, "second"),
    ];
    for (field, was, now) in [
        (ContactField::Notes, "NOTE:first", "NOTE:mine"),
        (ContactField::JobTitle, "TITLE:One", "TITLE:mine"),
        (ContactField::Company, "ORG:A;B;C", "ORG:mine;B;C"),
        (ContactField::Nickname, "NICKNAME:Le,Ni", "NICKNAME:mine,Ni"),
    ] {
        for mishap in [None, Some(Mishap::LostAnswer), Some(Mishap::Refused)] {
            let (mut world, id) = with_card(TWICE).await;
            assert_eq!(world.shelf.record("Lena").more, others);
            if let Some(mishap) = mishap {
                world.next_write(mishap);
            }
            let saved = done(world.change(&id, said(field, "mine")).await.unwrap());
            assert!(saved.is_as_wished, "{field:?} {mishap:?}");
            let text = file(&world, "x.vcf");
            let before = card(TWICE);
            for line in before.lines().filter(|line| *line != was) {
                assert!(text.contains(line), "{field:?}: {line} is lost");
            }
            assert!(text.contains(now) && !text.contains(was), "{text}");
            assert_eq!(world.shelf.record("Lena").more, others);
        }
    }
}

/// The next one takes the place of what is cleared, is not deleted by a second try, and it is not said that nothing is there.
#[tokio::test]
async fn what_is_cleared_lets_the_next_be_seen() {
    for mishap in [None, Some(Mishap::LostAnswer), Some(Mishap::Refused)] {
        let (mut world, id) = with_card(TWICE).await;
        if let Some(mishap) = mishap {
            world.next_write(mishap);
        }
        let wish = said(ContactField::Notes, "");
        let saved = done(world.change(&id, wish.clone()).await.unwrap());
        assert!(!saved.is_as_wished, "{mishap:?}");
        assert_eq!(world.card("Lena").notes, "second", "{mishap:?}");
        // Whoever clears that one too has none.
        let saved = done(world.change(&id, wish).await.unwrap());
        assert!(saved.is_as_wished, "{mishap:?}");
        assert_eq!(world.card("Lena").notes, "", "{mishap:?}");
    }
}

/// The answer is lost, nobody can look, and somebody else changes something before the second try: what is behind the note that
/// was cleared is not cleared too.
#[tokio::test]
async fn a_second_try_does_not_clear_the_next_one() {
    let (world, id) = with_card(TWICE).await;
    let kept = world.shelf.contact("Lena").kept.clone();
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.fail("PUT", "x.vcf", Fault::LostAnswer, 1);
    fake.fail("GET", "", Fault::status(500), 1_000);
    fake.fail("REPORT", "", Fault::status(500), 1_000);
    let work = ContactWork::Change {
        id,
        wish: Box::new(said(ContactField::Notes, "")),
    };
    world
        .send(&work, Some(&kept), Attempt::First)
        .await
        .unwrap_err();
    fake.recover();
    let text = file(&world, "x.vcf");
    assert!(!text.contains("NOTE:first"));
    fake.put("people", "x.vcf", text.replace("TITLE:One", "TITLE:Boss"));
    let again = Attempt::Again { last: at(0) };
    let saved = done(world.send(&work, Some(&kept), again).await.unwrap());
    assert!(!saved.is_as_wished);
    let text = file(&world, "x.vcf");
    assert!(
        text.contains("NOTE:second") && text.contains("TITLE:Boss"),
        "{text}"
    );
}

/// Somebody else cleared the same note, and the user changes the job as well: the note behind it is not in the way, and stays.
#[tokio::test]
async fn what_somebody_cleared_too_is_not_cleared_once_more() {
    let (mut world, id) = with_card(TWICE).await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    let text = file(&world, "x.vcf").replace("NOTE:first\r\n", "");
    fake.put("people", "x.vcf", text);
    let wish = ContactWish {
        notes: Some(String::new()),
        ..said(ContactField::JobTitle, "mine")
    };
    done(world.change(&id, wish).await.unwrap());
    let text = file(&world, "x.vcf");
    assert!(
        text.contains("NOTE:second") && text.contains("TITLE:mine"),
        "{text}"
    );
}

#[tokio::test]
async fn what_google_has_twice_is_said_and_stays() {
    let person = json!({
        "names": [{"givenName": "Lena"}],
        "nicknames": [{"value": "Le"}, {"value": "Ni"}],
        "organizations": [
            {"name": "A", "title": "One"},
            {"name": "Second", "department": "Dept", "title": "Two"},
            {"name": "Profile Ltd", "metadata": {"source": {"type": "PROFILE"}}},
        ],
    });
    let (mut world, id) = with_person(&person).await;
    let others = [
        more(ContactField::Nickname, "Ni"),
        more(ContactField::Company, "Second, Dept"),
        more(ContactField::JobTitle, "Two"),
    ];
    assert_eq!(world.shelf.record("Lena").more, others);
    for field in [ContactField::Company, ContactField::Nickname] {
        let saved = done(world.change(&id, said(field, "mine")).await.unwrap());
        assert!(saved.is_as_wished);
        assert_eq!(world.shelf.record("Lena").more, others, "{field:?}");
    }
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let now = fake.person("people/c1").unwrap();
    assert_eq!(now["organizations"][1]["name"], "Second");
    assert_eq!(now["nicknames"][1]["value"], "Ni");
}

// ----- How a group is written -----

fn all(world: &World) -> Vec<Member> {
    let all = world.shelf.contacts.values();
    let member = |stored: &my_mail_model::StoredContact| Member {
        place: world.place.clone(),
        id: stored.contact.id.clone(),
        uid: stored.contact.uid.clone(),
    };
    all.map(member).collect()
}

fn board() -> GroupKey {
    GroupKey::Name("Board A".to_owned())
}

fn delete_board(world: &World) -> ContactWork {
    ContactWork::DeleteGroup {
        group: board(),
        members: all(world),
    }
}

fn rename(world: &World, from: &str, to: &str) -> ContactWork {
    ContactWork::RenameGroup {
        group: GroupKey::Name(from.to_owned()),
        from: from.to_owned(),
        to: to.to_owned(),
        members: all(world),
    }
}

#[tokio::test]
async fn a_group_is_the_same_however_it_is_spaced() {
    let lines = "N:;Lena;;;\r\nFN:Lena\r\nCATEGORIES:Board  A,Other  one\r\n";
    let contact = json!({"displayName": "Lena", "givenName": "Lena", "categories": ["Board  A", "Other  one"]});
    let (mut world, _) = with_card(lines).await;
    assert_eq!(world.shelf.record("Lena").groups[0], board());
    // Nobody joins it twice.
    let join = ContactWork::ChangeMembers {
        group: board(),
        join: all(&world),
        leave: Vec::new(),
    };
    assert!(done(world.act(join.clone()).await.unwrap()).is_as_wished);
    assert_eq!(world.writes(), 0);
    let work = rename(&world, "Board A", "New");
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
    let text = file(&world, "x.vcf");
    // The other one is as it was written.
    assert!(text.contains("CATEGORIES:New,Other  one\r\n"), "{text}");
    let (mut world, _) = with_card(lines).await;
    let work = delete_board(&world);
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
    let text = file(&world, "x.vcf");
    assert!(text.contains("CATEGORIES:Other  one\r\n"), "{text}");

    let (mut world, id) = in_outlook(&contact).await;
    assert_eq!(world.shelf.record("Lena").groups[0], board());
    assert!(done(world.act(join_all(&world)).await.unwrap()).is_as_wished);
    assert_eq!(world.writes(), 0);
    let work = rename(&world, "Board A", "New");
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
    let groups = outlooks_groups(&world, &id);
    assert_eq!(groups.as_array().unwrap().len(), 2, "{groups}");
    assert!(groups.to_string().contains("\"New\""), "{groups}");
    let (mut world, id) = in_outlook(&contact).await;
    let work = delete_board(&world);
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
    assert_eq!(outlooks_groups(&world, &id), json!(["Other  one"]));
}

fn join_all(world: &World) -> ContactWork {
    ContactWork::ChangeMembers {
        group: board(),
        join: all(world),
        leave: Vec::new(),
    }
}

/// "board" becomes "Board", which Outlook takes for the same.
#[tokio::test]
async fn a_group_is_written_as_the_user_wrote_it() {
    let contact = json!({"displayName": "Lena", "givenName": "Lena", "categories": ["board"]});
    let (mut world, id) = in_outlook(&contact).await;
    world.next_write(Mishap::LostAnswer);
    let work = rename(&world, "board", "Board");
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
    assert_eq!(outlooks_groups(&world, &id), json!(["Board"]));
}

/// Outlook answers with the old name all the same.
#[tokio::test]
async fn a_name_outlook_does_not_take_is_not_said_to_be_taken() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let server = answering(
        |_, _| json!({"id": "c1", "displayName": "Lena", "givenName": "Lena", "categories": ["board"]}),
    );
    let server = server.await;
    let client = microsoft_at(fake.config(), &server);
    let work = ContactWork::RenameGroup {
        group: GroupKey::Name("board".to_owned()),
        from: "board".to_owned(),
        to: "Board".to_owned(),
        members: vec![Member {
            place: world.place.clone(),
            id: "c1".parse().unwrap(),
            uid: None,
        }],
    };
    let call = my_mail_model::ContactCall {
        place: world.place.clone(),
        work,
        at: at(0),
    };
    let saved = done(client.write(&call, None, Attempt::First).await.unwrap());
    assert!(!saved.is_as_wished && saved.missing.is_empty());
}

/// A server that keeps the old names all the same.
#[tokio::test]
async fn a_group_that_stays_is_not_said_to_be_gone() {
    let manner = Manner {
        drops: vec![
            "X-ADDRESSBOOKSERVER-MEMBER".to_owned(),
            "CATEGORIES".to_owned(),
        ],
        ..Manner::default()
    };
    let mut world = World::dav("a server", manner).await;
    world.put_lena();
    world.read().await;
    let join = ContactWork::ChangeMembers {
        group: board(),
        join: all(&world),
        leave: Vec::new(),
    };
    assert!(!done(world.act(join).await.unwrap()).is_as_wished);
    let work = create(vec![board()]);
    assert!(!done(world.act(work).await.unwrap()).is_as_wished);
}

#[tokio::test]
async fn outlook_has_one_page_and_it_is_the_companys() {
    let page = |label| ContactWish {
        pages: Some(vec![ContactPage {
            address: "https://example.com".to_owned(),
            label,
        }]),
        ..ContactWish::default()
    };
    for (label, is_kept) in [(ContactLabel::Work, true), (ContactLabel::Other, false)] {
        let mut world = World::microsoft().await;
        let lena = world.put_lena();
        world.read().await;
        let saved = done(world.change(&lena, page(label.clone())).await.unwrap());
        assert_eq!(saved.is_as_wished, is_kept, "{label:?}");
        assert_eq!(
            world.card("Lena Fischer").pages[0].label,
            ContactLabel::Work
        );
        let card = my_mail_model::ContactCard {
            nickname: "Le".to_owned(),
            ..my_mail_model::ContactCard::default().with(&page(label.clone()))
        };
        let work = ContactWork::Create {
            key: NewItemKey::random(at(0)),
            card: Box::new(card),
            groups: Vec::new(),
        };
        let saved = done(world.act(work).await.unwrap());
        assert_eq!(saved.is_as_wished, is_kept, "{label:?}");
    }
}

// ----- What is left out -----

/// The contact is wanted, though its group is gone.
#[tokio::test]
async fn a_new_contact_whose_group_is_gone_is_there_without_it() {
    let mut world = World::dav("a server", Manner::default()).await;
    let group: RemoteId = "https://dav.example.org/addressbooks/ann@example.org/people/gone.vcf"
        .parse()
        .unwrap();
    let work = create(vec![GroupKey::Item(group)]);
    let saved = done(world.act(work).await.unwrap());
    assert!(!saved.is_as_wished);
    assert_eq!(world.card("Mia Keller").name.family, "Keller");
}

async fn answering(answer: impl Fn(&str, &str) -> Value + Send + Sync + 'static) -> MockServer {
    let server = MockServer::start().await;
    let at = server.uri();
    let respond = move |request: &Request| {
        ResponseTemplate::new(200).set_body_json(answer(&at, request.url.path()))
    };
    Mock::given(wiremock::matchers::any())
        .respond_with(respond)
        .mount(&server)
        .await;
    server
}

fn microsoft_at(config: my_mail_graph::GraphConfig, server: &MockServer) -> Client {
    let at = GraphEndpoint::at(format!("{}/v1.0", server.uri()).parse().unwrap()).unwrap();
    let config = config.with_endpoint(at);
    let client = GraphClient::new(config, Arc::new(FakeTokens::default())).unwrap();
    Contacts::microsoft(client, AccountKind::WorkOrSchool)
}

fn google_at(world: &World, server: &MockServer) -> Client {
    let Fake::Google(fake) = &world.fake else {
        unreachable!()
    };
    let root: url::Url = format!("{}/", server.uri()).parse().unwrap();
    let config = fake.contacts_config().at(root);
    let client = my_mail_google::ContactsClient::new(config, fake.tokens()).unwrap();
    let scope = "https://www.googleapis.com/auth/contacts";
    let granted = my_mail_gmail::sign_in::scope::GrantedScopes::new(scope);
    Contacts::google(client, &granted, true).unwrap()
}

/// One without an id may be one that is stored: the round says so, and nothing is concluded from what it does not name.
#[tokio::test]
async fn one_without_a_name_is_counted() {
    let world = World::microsoft().await;
    let Fake::Microsoft(fake) = &world.fake else {
        unreachable!()
    };
    let server = answering(|at, _| {
        let link = format!("{at}/v1.0/me/contactFolders/friends/contacts/delta?$deltatoken=x");
        json!({"value": [{"displayName": "No id"}], "@odata.deltaLink": link})
    });
    let server = server.await;
    let client = microsoft_at(fake.config(), &server);
    let round = client.round(&"friends".parse().unwrap(), None).await;
    let round = round.unwrap();
    assert_eq!((round.unnamed, round.news.len()), (1, 0));

    let world = World::google().await;
    let server = answering(|_, path| {
        if path.contains("contactGroups") {
            json!({"contactGroups": []})
        } else {
            json!({"connections": [{"names": [{"givenName": "No id"}]}], "nextSyncToken": "x"})
        }
    });
    let server = server.await;
    let client = google_at(&world, &server);
    let round = client.round(&world.place, None).await.unwrap();
    assert_eq!((round.unnamed, round.news.len()), (1, 1));

    let mut world = World::dav("a server", Manner::default()).await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    // Longer than an id can be.
    let name = format!("{}.vcf", "a".repeat(4_100));
    fake.put("people", &name, card("N:;A;;;\r\nFN:A\r\n"));
    let round = world.read().await.remove(0);
    assert_eq!((round.unnamed, round.news.len()), (1, 0));
}

/// A group that cannot be read is no group that is gone.
#[tokio::test]
async fn groups_google_does_not_give_whole_are_not_all_there_are() {
    for (bad, is_all) in [(json!({"name": "No id"}), false), (json!(null), true)] {
        let groups = move || {
            let board = json!({"resourceName": "contactGroups/1", "etag": "e", "name": "Board", "groupType": "USER_CONTACT_GROUP"});
            let all = [board, bad.clone()];
            all.into_iter()
                .filter(|one| !one.is_null())
                .collect::<Vec<_>>()
        };
        let world = World::google().await;
        let server = answering(move |_, path| {
            if path.contains("contactGroups") {
                json!({"contactGroups": groups()})
            } else {
                json!({"connections": [], "nextSyncToken": "x"})
            }
        });
        let server = server.await;
        let client = google_at(&world, &server);
        let round = client.round(&world.place, None).await.unwrap();
        assert_eq!(round.news.len(), 1);
        let says_all = matches!(&round.news[0], ContactNews::AllGroups(all) if all.len() == 1);
        assert_eq!(says_all, is_all, "{:?}", round.news);
        let names_one = matches!(&round.news[0], ContactNews::Group(one) if one.name == "Board");
        assert_eq!(names_one, !is_all, "{:?}", round.news);
    }
}

/// What is stored under an id Google had before is the same contact.
#[tokio::test]
async fn a_contact_with_a_new_id_takes_what_was_stored_along() {
    let person = json!({
        "names": [{"givenName": "Lena"}],
        "metadata": {"previousResourceNames": ["people/c0", "people/c1"]},
    });
    let world = World::google().await;
    let person = move || {
        let mut person = person.clone();
        person["resourceName"] = json!("people/c1");
        person["metadata"]["sources"] = json!([{"type": "CONTACT", "id": "1", "etag": "e"}]);
        person
    };
    let server = answering(move |_, path| {
        if path.contains("contactGroups") {
            json!({"contactGroups": []})
        } else {
            json!({"connections": [person()], "nextSyncToken": "x"})
        }
    });
    let server = server.await;
    let client = google_at(&world, &server);
    let round = client.round(&world.place, None).await.unwrap();
    let renamed = ContactNews::Renamed {
        from: "people/c0".parse().unwrap(),
        to: "people/c1".parse().unwrap(),
    };
    // Before the contact itself, and not from the id it has.
    assert_eq!(round.news.len(), 3, "{:?}", round.news);
    assert_eq!(round.news[1], renamed);
    assert!(matches!(&round.news[2], ContactNews::Contact(_)));
}

/// The cursor as it is after the file was asked for so often, the last time long ago.
fn after_tries(round: &ContactRound, tries: u32) -> Cursor {
    fn set(value: &mut Value, tries: u32) {
        match value {
            Value::Object(object) => {
                if object.contains_key("tries") {
                    object.insert("tries".to_owned(), json!(tries));
                    let since = object["since"].clone();
                    object.insert("next".to_owned(), since);
                }
                object.values_mut().for_each(|value| set(value, tries));
            }
            Value::Array(all) => all.iter_mut().for_each(|value| set(value, tries)),
            _ => {}
        }
    }
    let mut value: Value = serde_json::from_str(round.cursor.as_str()).unwrap();
    set(&mut value, tries);
    Cursor::from_stored(value.to_string())
}

/// A card the server names and does not give stays as it is stored, also when everything is read anew, and after many tries it
/// is said.
#[tokio::test]
async fn a_card_that_does_not_come_is_not_gone_and_is_said_in_the_end() {
    let manner = Manner {
        syncs: false,
        has_ctag: false,
        ..Manner::default()
    };
    let mut world = World::dav("a plain server", manner).await;
    let id = world.put_lena();
    world.read().await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    fake.fail("GET", "lena.vcf", Fault::status(500), 1_000);
    fake.fail("REPORT", "", Fault::status(500), 1_000);
    world.cursor = None;
    let round = world.read().await.pop().unwrap();
    assert!(round.is_full && round.stuck.is_empty(), "{round:?}");
    assert_eq!(round.news, [ContactNews::Unreadable(id.clone())]);
    world.shelf.record("Lena Fischer");
    world.cursor = Some(after_tries(&round, 4));
    let round = world.read().await.pop().unwrap();
    assert_eq!(round.stuck, [id]);
    world.shelf.record("Lena Fischer");
}

/// "with up to 100 phones": of a list that is that long nobody knows whether it is all.
#[tokio::test]
async fn what_was_not_read_whole_is_not_written() {
    let phones: Vec<Value> = (0..100)
        .map(|number| json!({"value": format!("+49 170 {number}"), "type": "mobile"}))
        .collect();
    let person = json!({"names": [{"givenName": "Lena"}], "phoneNumbers": phones});
    let (mut world, id) = with_person(&person).await;
    let record = world.shelf.record("Lena");
    assert_eq!(record.in_part, [ContactField::Phones]);
    let before = world.writes();
    let error = world.change(&id, mobile("1")).await.unwrap_err();
    let refusal = ContactRefusal::NotReadWhole(ContactField::Phones);
    assert_eq!(error.refusal(), Some(refusal));
    assert_eq!(world.writes(), before);
    // Another field can be changed, and this one after the contact was read by itself.
    done(
        world
            .change(&id, said(ContactField::Notes, "x"))
            .await
            .unwrap(),
    );
    let whole = world.client.contact(&world.place, &id).await.unwrap();
    world.shelf.apply(&[whole]);
    done(world.change(&id, mobile("1")).await.unwrap());
}

/// A group knows its people by a name that can be written in several ways.
#[tokio::test]
async fn whoever_leaves_a_group_that_is_a_card_is_out_of_it() {
    let uid = "4FBE8971-0BC3-424C-9C26-36C3E1EFF6B1";
    let (mut world, _) = with_card("N:;Lena;;;\r\nFN:Lena\r\n").await;
    let Fake::Dav(fake) = &world.fake else {
        unreachable!()
    };
    let lena = card("N:;Lena;;;\r\nFN:Lena\r\n").replace("UID:x", &format!("UID:{uid}"));
    fake.put("people", "x.vcf", lena);
    let group = format!(
        "N:Board;;;;\r\nFN:Board\r\nX-ADDRESSBOOKSERVER-KIND:group\r\n\
         X-ADDRESSBOOKSERVER-MEMBER:urn:uuid:{}\r\n",
        uid.to_lowercase()
    );
    fake.put("people", "g.vcf", card(&group).replace("UID:x", "UID:g"));
    world.read().await;
    let shown = world.shelf.groups.values().next().unwrap();
    let members = shown.members.clone().unwrap();
    let contact = world.shelf.record("Lena").uid.clone().unwrap();
    assert_eq!(members, [GroupMember::Contact(contact)]);
    let work = ContactWork::ChangeMembers {
        group: world.shelf.key("Board"),
        join: Vec::new(),
        leave: all(&world),
    };
    assert!(done(world.act(work).await.unwrap()).is_as_wished);
    assert!(!file(&world, "g.vcf").contains("MEMBER"));
}

/// The contact is found by its key, whoever asks a second time.
#[tokio::test]
async fn a_first_try_makes_what_a_second_finds() {
    let world = World::dav("a server", Manner::default()).await;
    let work = create(Vec::new());
    for attempt in [Attempt::First, Attempt::Again { last: at(0) }] {
        let saved = done(world.send(&work, None, attempt).await.unwrap());
        assert!(saved.is_as_wished);
        assert_eq!(world.count(), 1);
    }
}
