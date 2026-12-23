//! Contacts, groups, favourites and the directory, against the fake.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use common::*;
use my_mail_google::fake::{FakeGoogle, FakeTokens, Fault};
use my_mail_google::{
    ContactCard, ContactChange, ContactField, ContactId, ContactName, ContactOutcome,
    ContactRecord, ContactsClient, ErrorKind, Feature, GoogleError, GroupId, SettledContact,
};
use my_mail_ical::{Email, Label, PostalAddress};
use serde_json::{Value, json};

fn lena() -> Value {
    json!({
        "names": [{"givenName": "Lena", "familyName": "Fischer", "displayName": "Lena Fischer"}],
        "emailAddresses": [{"value": "lena@example.com", "type": "work", "displayName": "Lena"}],
        "biographies": [{"value": "Prefers mornings", "contentType": "TEXT_PLAIN"}],
        "photos": [{"url": "https://example.com/p.png"}],
    })
}

fn who(id: &str) -> ContactId {
    ContactId::new(id).unwrap()
}

async fn seen(client: &ContactsClient<FakeTokens>, id: &str) -> ContactRecord {
    client.contact(&who(id)).await.unwrap().unwrap()
}

fn changed(outcome: ContactOutcome) -> ContactRecord {
    match outcome {
        ContactOutcome::Changed(contact) => *contact,
        other => panic!("{other:?}"),
    }
}

fn names(changes: &[ContactChange]) -> Vec<String> {
    changes
        .iter()
        .map(|change| match change {
            ContactChange::Upsert(contact) => format!("+{}", contact.id.as_str()),
            ContactChange::Removed(id) => format!("-{}", id.as_str()),
            ContactChange::Unreadable(id) => format!("?{}", id.as_str()),
        })
        .collect()
}

fn mutations(google: &FakeGoogle) -> usize {
    google
        .asked()
        .iter()
        .filter(|asked| !asked.line.starts_with("GET"))
        .count()
}

#[tokio::test]
async fn rounds_say_who_changed() {
    limited(async {
        let (google, client) = contacts().await;
        for name in ["people/c1", "people/c2", "people/c3"] {
            google.put_person(name, &lena());
        }
        google.pages_of(2);
        google.begin_with_empty_pages();
        let first = client.contact_round(None).await.unwrap();
        assert!(first.is_full && first.unnamed == 0);
        assert_eq!(
            names(&first.changes),
            ["+people/c1", "+people/c2", "+people/c3"]
        );
        google.delete_person("people/c2");
        google.put_person("people/c3", &json!({"names": [{"givenName": "Mira"}]}));
        let second = client.contact_round(Some(&first.cursor)).await.unwrap();
        assert_eq!(names(&second.changes), ["-people/c2", "+people/c3"]);
        assert!(!second.is_full);
        google.expire_cursors();
        let error = client
            .contact_round(Some(&second.cursor))
            .await
            .unwrap_err();
        assert!(
            matches!(error, GoogleError::CursorExpired { .. }),
            "{error:?}"
        );
        assert_eq!(client.contact_round(None).await.unwrap().changes.len(), 2);
        google.fail("GET people/me/connections", 1, Fault::status(410, "gone"));
        let error = client
            .contact_round(Some(&second.cursor))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::HistoryExpired);
        google.fail("GET people/me/connections", 9, Fault::throttled(60));
        let error = client
            .contact_round(Some(&second.cursor))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Throttled);
    })
    .await;
}

#[tokio::test]
async fn one_who_cannot_be_read_does_not_fail_the_round() {
    limited(async {
        let (google, client) = contacts().await;
        google.fail("GET people/me/connections", 1, Fault::Body(json!({
            "connections": [{"resourceName": "people/c1"}, 7, {"resourceName": "people/c2", "metadata": {"sources": [{"type": "CONTACT", "etag": "#1"}]}}],
            "nextSyncToken": "x"
        }).to_string()));
        let round = client.contact_round(None).await.unwrap();
        assert_eq!((names(&round.changes), round.unnamed), (vec!["?people/c1".to_owned(), "+people/c2".to_owned()], 1));
    })
    .await;
}

#[tokio::test]
async fn a_new_contact_is_made_once_whatever_is_lost() {
    limited(async {
        let (google, client) = contacts().await;
        let family = client.create_group("Family").await.unwrap();
        let mut card = ContactCard::default();
        let name = ContactName::random().unwrap();
        assert!(client.create_contact(&card, &[], &name).await.is_err());
        card.name.given = "Lena".to_owned();
        card.emails = vec![Email {
            address: "lena@example.com".to_owned(),
            label: Label::Work,
            is_preferred: true,
        }];
        google.delay_new_people();
        google.fail("POST people:createContact", 1, Fault::LostAnswer);
        let error = client
            .create_contact(&card, std::slice::from_ref(&family.id), &name)
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        // Not in the list is no proof.
        assert_eq!(
            client.settle_new_contact(&name).await.unwrap(),
            SettledContact::NotSeen
        );
        google.show_delayed();
        google.begin_with_empty_pages();
        let SettledContact::Done(contact) = client.settle_new_contact(&name).await.unwrap() else {
            panic!("it is there");
        };
        assert_eq!(contact.card, card);
        assert_eq!(contact.groups, [GroupId::my_contacts(), family.id]);
        assert_eq!(contact.made_as, Some(name));
        assert_eq!(google.count_people(), 1);
        google.fail("POST people:createContact", 1, Fault::Body("{}".to_owned()));
        let error = client
            .create_contact(&card, &[], &ContactName::random().unwrap())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    })
    .await;
}

#[tokio::test]
async fn only_what_the_user_changed_is_written() {
    limited(async {
        let (google, client) = contacts().await;
        google.put_person("people/c1", &lena());
        let old = seen(&client, "people/c1").await;
        // Somebody writes notes meanwhile: another field is no conflict.
        google.put_person("people/c1", &json!({"biographies": [{"value": "Newer"}]}));
        let mut wanted = old.card.clone();
        wanted.emails.push(Email {
            address: "lena@example.net".to_owned(),
            label: Label::Home,
            is_preferred: false,
        });
        let now = changed(client.change_contact(&old, &wanted).await.unwrap());
        assert_eq!(
            (now.card.notes.as_str(), now.card.emails.len()),
            ("Newer", 2)
        );
        let kept = google.person("people/c1").unwrap();
        assert_eq!(
            kept["emailAddresses"][0]["displayName"], "Lena",
            "what is not understood stays"
        );
        assert_eq!(kept["photos"], lena()["photos"], "pictures are left alone");
        let asked = google.take_asked();
        let last = &asked.last().unwrap();
        assert!(
            last.line.contains("updatePersonFields=emailAddresses&"),
            "{}",
            last.line
        );
        assert_eq!(last.body.get("biographies"), None);
        // The same field: nothing is written over.
        google.put_person(
            "people/c1",
            &json!({"emailAddresses": [{"value": "new@example.com"}]}),
        );
        let mut wanted = now.card.clone();
        wanted.emails.pop();
        let ContactOutcome::ChangedElsewhere { now: there, fields } =
            client.change_contact(&now, &wanted).await.unwrap()
        else {
            panic!("a conflict");
        };
        assert_eq!(
            (fields, there.card.emails.len()),
            (vec![ContactField::Emails], 1)
        );
        assert_eq!(mutations(&google), 0);
        // Nothing to change is not sent.
        changed(client.change_contact(&there, &there.card).await.unwrap());
        assert_eq!(mutations(&google), 0);
        assert!(
            client
                .change_contact(&there, &ContactCard::default())
                .await
                .is_err()
        );
    })
    .await;
}

#[tokio::test]
async fn a_change_in_the_last_instant_and_a_lost_answer() {
    limited(async {
        let (google, client) = contacts().await;
        google.put_person("people/c1", &lena());
        let old = seen(&client, "people/c1").await;
        let mut wanted = old.card.clone();
        wanted.nickname = "Leni".to_owned();
        google.fail("PATCH", 1, Fault::status(400, "failedPrecondition"));
        let now = changed(client.change_contact(&old, &wanted).await.unwrap());
        assert_eq!(
            (now.card.nickname.as_str(), mutations(&google)),
            ("Leni", 2)
        );
        google.take_asked();
        wanted.nickname = "Lenchen".to_owned();
        google.fail("PATCH", 1, Fault::LostAnswer);
        changed(client.change_contact(&now, &wanted).await.unwrap());
        assert_eq!(mutations(&google), 1);
        google.fail("PATCH", 9, Fault::LostRequest);
        wanted.nickname = "L".to_owned();
        let error = client.change_contact(&now, &wanted).await;
        assert!(
            matches!(error, Ok(ContactOutcome::ChangedElsewhere { .. })),
            "Lenchen is newer than Leni"
        );
        let now = seen(&client, "people/c1").await;
        let error = client.change_contact(&now, &wanted).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        google.delete_person("people/c1");
        assert_eq!(
            client.change_contact(&now, &wanted).await.unwrap(),
            ContactOutcome::Gone
        );
    })
    .await;
}

#[tokio::test]
async fn what_was_not_read_whole_is_not_written() {
    limited(async {
        let (google, client) = contacts().await;
        let many: Vec<Value> = (0..100).map(|at| json!({"value": format!("a{at}@example.com")})).collect();
        google.put_person("people/c1", &json!({"emailAddresses": many, "biographies": [{"value": "<b>x</b>", "contentType": "TEXT_HTML"}]}));
        let round = client.contact_round(None).await.unwrap();
        let ContactChange::Upsert(listed) = &round.changes[0] else {
            panic!("a contact");
        };
        assert_eq!(listed.in_part, [ContactField::Emails, ContactField::Notes]);
        let mut wanted = listed.card.clone();
        wanted.emails.pop();
        assert!(matches!(client.change_contact(listed, &wanted).await, Err(GoogleError::InvalidInput(_))));
        let whole = seen(&client, "people/c1").await;
        assert_eq!(whole.in_part, [ContactField::Notes]);
        assert_eq!(changed(client.change_contact(&whole, &wanted).await.unwrap()).card.emails.len(), 99);
        let mut wanted = whole.card.clone();
        wanted.notes = "y".to_owned();
        assert!(client.change_contact(&whole, &wanted).await.is_err());
    })
    .await;
}

#[tokio::test]
async fn a_contact_is_deleted_as_it_was_seen() {
    limited(async {
        let (google, client) = contacts().await;
        google.put_person("people/c1", &lena());
        let old = seen(&client, "people/c1").await;
        google.put_person(
            "people/c1",
            &json!({"phoneNumbers": [{"value": "+49 30 5550 0142"}]}),
        );
        let ContactOutcome::ChangedElsewhere { now, fields } =
            client.delete_contact(&old).await.unwrap()
        else {
            panic!("somebody wrote a number");
        };
        assert_eq!(
            (fields, google.count_people()),
            (vec![ContactField::Phones], 1)
        );
        google.fail("DELETE", 1, Fault::LostAnswer);
        assert_eq!(
            client.delete_contact(&now).await.unwrap_err().kind(),
            ErrorKind::Offline
        );
        // Called again it finds nobody.
        assert_eq!(
            client.delete_contact(&now).await.unwrap(),
            ContactOutcome::Gone
        );
        assert_eq!(
            client.delete_contact(&now).await.unwrap(),
            ContactOutcome::Gone
        );
        assert_eq!(google.count_people(), 0);
    })
    .await;
}

#[tokio::test]
async fn groups_and_stars() {
    limited(async {
        let (google, client) = contacts().await;
        for at in 1..=3 {
            google.put_person(&format!("people/c{at}"), &lena());
        }
        google.begin_with_empty_pages();
        google.fail("POST contactGroups", 1, Fault::LostAnswer);
        let group = client.create_group("Rowing").await.unwrap();
        assert_eq!(client.create_group("Rowing").await.unwrap().id, group.id, "there is one of the name");
        assert_eq!(client.groups().await.unwrap().all.len(), 1, "Google's own are not shown");
        let other = client.create_group("Choir").await.unwrap();
        assert_eq!(client.rename_group(&other.id, "Rowing").await.unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert_eq!(client.rename_group(&other.id, "Band").await.unwrap().unwrap().name, "Band");
        assert!(client.rename_group(&GroupId::starred(), "x").await.is_err());
        assert!(client.delete_group(&GroupId::my_contacts()).await.is_err());
        assert!(client.create_group(" ").await.is_err());

        let people = [who("people/c1"), who("people/c2"), who("people/c9")];
        let answer = client.change_members(&group.id, &people, &[]).await.unwrap();
        assert_eq!(answer.gone, [who("people/c9")]);
        assert_eq!(client.members(&group.id).await.unwrap().unwrap(), people[..2]);
        assert!(client.star(&people[0], true).await.unwrap());
        assert!(!client.star(&people[2], true).await.unwrap());
        assert!(seen(&client, "people/c1").await.is_starred());
        assert_eq!(client.members(&GroupId::starred()).await.unwrap().unwrap().len(), 1);
        client.star(&people[0], false).await.unwrap();
        assert!(!seen(&client, "people/c1").await.is_starred());
        assert!(client.change_members(&GroupId::my_contacts(), &[], &people).await.is_err());
        // The last group somebody is in.
        google.put_person("people/c3", &json!({"memberships": [{"contactGroupMembership": {"contactGroupResourceName": group.id.as_str()}}]}));
        let answer = client.change_members(&group.id, &[], &[who("people/c3")]).await.unwrap();
        assert_eq!(answer.kept, [who("people/c3")]);
        // Google counts more than it names.
        let short = json!({"resourceName": group.id.as_str(), "name": "Rowing", "groupType": "USER_CONTACT_GROUP", "memberCount": 3, "memberResourceNames": ["people/c1"]});
        google.fail("GET contactGroups/", 1, Fault::Body(short.to_string()));
        assert!(client.members(&group.id).await.is_err());

        client.delete_group(&group.id).await.unwrap();
        client.delete_group(&group.id).await.unwrap();
        assert_eq!(client.members(&group.id).await.unwrap(), None);
        assert_eq!(google.count_people(), 3, "the people stay");
    })
    .await;
}

#[tokio::test]
async fn a_large_change_of_a_group_goes_in_parts() {
    limited(async {
        let (google, client) = contacts().await;
        let people: Vec<ContactId> = (0..1_500).map(|at| who(&format!("people/x{at}"))).collect();
        let answer = client
            .change_members(&GroupId::starred(), &people, &[])
            .await
            .unwrap();
        assert_eq!(
            (answer.gone.len(), count(&google, "members:modify")),
            (1_500, 2)
        );
        assert_eq!(
            client
                .change_members(&GroupId::starred(), &[], &[])
                .await
                .unwrap(),
            my_mail_google::MembershipAnswer::default()
        );
    })
    .await;
}

#[tokio::test]
async fn the_directory_is_searched_only_when_asked() {
    limited(async {
        let (google, client) = contacts().await;
        google.add_to_directory(&json!({
            "resourceName": "people/1", "names": [{"displayName": "Jonas Weber", "givenName": "Jonas"}],
            "emailAddresses": [{"value": "j.weber@example.com"}, {"metadata": {"primary": true}, "value": "jonas@example.com"}, {"value": "none"}],
            "organizations": [{"title": "Engineer", "department": "Platform", "name": "Example Ltd"}]
        }));
        google.add_to_directory(&json!({"names": [{"displayName": "Jonas without address"}]}));
        google.begin_with_empty_pages();
        client.contact_round(None).await.unwrap();
        assert_eq!(count(&google, "Directory"), 0);
        let found = client.search_directory("jonas").await.unwrap();
        assert_eq!((found.people.len(), found.is_cut), (1, false), "an empty first page is not the end");
        assert_eq!(found.people[0].emails[0].as_str(), "jonas@example.com");
        assert_eq!((found.people[0].emails.len(), found.people[0].job_title.as_str()), (2, "Engineer"));
        assert!(client.search_directory(" ").await.is_err());
        for at in 0..60 {
            google.add_to_directory(&json!({"emailAddresses": [{"value": format!("jonas{at}@example.com")}]}));
        }
        let found = client.search_directory("jonas").await.unwrap();
        assert_eq!((found.people.len(), found.is_cut), (50, true));
        let scopes: Vec<&str> = Feature::Contacts.scopes().iter().map(my_mail_gmail::sign_in::scope::Scope::as_str).collect();
        google.grant(&scopes);
        client.contact_round(None).await.unwrap();
        assert_eq!(client.search_directory("jonas").await.unwrap_err().kind(), ErrorKind::PermissionMissing);
        google.fail("Directory", 1, Fault::status(403, "forbidden"));
        assert_eq!(client.search_directory("jonas").await.unwrap_err().kind(), ErrorKind::AccessDenied);
    })
    .await;
}

#[tokio::test]
async fn changes_go_one_after_the_other() {
    limited(async {
        let (google, client) = contacts().await;
        google.put_person("people/c1", &lena());
        google.fail(
            "members:modify",
            1,
            Fault::Slow(std::time::Duration::from_millis(80)),
        );
        let other = client.in_background();
        let id = who("people/c1");
        let begun = std::time::Instant::now();
        let (first, second) = tokio::join!(client.star(&id, true), other.star(&id, false));
        assert!(first.unwrap() && second.unwrap());
        assert!(begun.elapsed() >= std::time::Duration::from_millis(80));
        assert!(
            !seen(&client, "people/c1").await.is_starred(),
            "in the order they were asked for"
        );
    })
    .await;
}

#[tokio::test]
async fn an_address_in_one_piece_is_shown_and_stays() {
    limited(async {
        let (google, client) = contacts().await;
        let written = "Hafenplatz 4\n10963 Berlin";
        google.put_person("people/c1", &json!({"names": [{"givenName": "Lena"}], "addresses": [{"formattedValue": written, "type": "home"}]}));
        let old = seen(&client, "people/c1").await;
        assert_eq!(old.card.addresses.len(), 1);
        assert_eq!(old.card.addresses[0].street, written);
        let mut wanted = old.card.clone();
        wanted.addresses.push(PostalAddress {
            street: "Neue Str. 1".to_owned(),
            label: Label::Work,
            ..PostalAddress::default()
        });
        let now = changed(client.change_contact(&old, &wanted).await.unwrap());
        let there = google.person("people/c1").unwrap()["addresses"].clone();
        assert_eq!(there[0]["formattedValue"], written, "{there}");
        assert_eq!(there[1]["streetAddress"], "Neue Str. 1", "{there}");
        // Its label alone changes nothing of it; new words take the place of all of it.
        let mut wanted = now.card.clone();
        wanted.addresses[0].label = Label::Other;
        let now = changed(client.change_contact(&now, &wanted).await.unwrap());
        let there = google.person("people/c1").unwrap()["addresses"][0].clone();
        assert_eq!((&there["formattedValue"], &there["type"]), (&json!(written), &json!("other")));
        let mut wanted = now.card.clone();
        wanted.addresses[0].street = "Hafenplatz 5".to_owned();
        changed(client.change_contact(&now, &wanted).await.unwrap());
        let there = google.person("people/c1").unwrap()["addresses"].to_string();
        assert!(there.contains("Hafenplatz 5") && !there.contains("Hafenplatz 4"), "{there}");
    })
    .await;
}

#[tokio::test]
async fn a_lost_new_contact_is_found_by_its_own_name_only() {
    limited(async {
        let (_google, client) = contacts().await;
        let mut card = ContactCard::default();
        card.name.given = "Lena".to_owned();
        let (one, other) = (
            ContactName::random().unwrap(),
            ContactName::random().unwrap(),
        );
        let first = client.create_contact(&card, &[], &one).await.unwrap();
        assert_eq!(
            client.settle_new_contact(&other).await.unwrap(),
            SettledContact::NotSeen
        );
        client.create_contact(&card, &[], &other).await.unwrap();
        let SettledContact::Done(found) = client.settle_new_contact(&one).await.unwrap() else {
            panic!("it is there");
        };
        assert_eq!(found.id, first.id);
    })
    .await;
}
