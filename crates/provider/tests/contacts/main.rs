//! Contacts behave the same whoever keeps them: every test here runs against the fakes of Microsoft Graph, of Google, and of
//! two `CardDAV` servers, unless it is about what only one of them does.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod after_own;
#[path = "../../../sync/tests/common/fake.rs"]
mod graph;
mod missing;
mod own_ways;
mod saving;
mod world;

use my_mail_model::{
    ContactCard, ContactDay, ContactField, ContactGroups, ContactLabel, ContactNews,
    ContactOutcome, ContactPhone, ContactWish, ContactWork, GroupKey, Kept, NewItemKey, PersonName,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::contacts::{Attempt, ContactRefusal};
use world::{Elsewhere, Fake, Mishap, NEW_JOB, NEW_MOBILE, World, at, done};

fn mobile(number: &str) -> ContactWish {
    ContactWish {
        phones: Some(vec![ContactPhone {
            number: number.to_owned(),
            label: ContactLabel::Mobile,
            is_preferred: false,
        }]),
        ..ContactWish::default()
    }
}

fn mia() -> ContactCard {
    let name = PersonName {
        given: "Mia".to_owned(),
        family: "Keller".to_owned(),
        ..PersonName::default()
    };
    ContactCard {
        name,
        notes: "Met in Hamburg\nLikes tea".to_owned(),
        ..ContactCard::default().with(&mobile("+49 170 555 0100"))
    }
}

fn create(groups: Vec<GroupKey>) -> ContactWork {
    ContactWork::Create {
        key: NewItemKey::random(at(0)),
        card: Box::new(mia()),
        groups,
    }
}

#[tokio::test]
async fn a_contact_reads_the_same_everywhere() {
    for mut world in World::all().await {
        world.put_lena();
        let rounds = world.read().await;
        assert!(rounds[0].is_full, "{}", world.name);
        let lena = world.shelf.record("Lena Fischer");
        assert_eq!(lena.card.name.family, "Fischer");
        assert_eq!(lena.card.company, "Example Ltd");
        assert_eq!(lena.card.job_title, "Designer");
        assert_eq!(lena.card.emails[0].address, "lena@example.com");
        assert_eq!(lena.card.emails[0].label, ContactLabel::Other);
        assert_eq!(lena.card.phones, mobile("+49 170 555 0142").phones.unwrap());
        assert_eq!(lena.card.notes, "Prefers mornings");
        assert_eq!(lena.card.birthday, ContactDay::Unsaid);
        assert!(lena.in_part.is_empty() && lena.groups.is_empty() && !lena.is_favourite);
        assert!(!format!("{rounds:?}").contains("Lena"));
    }
}

#[tokio::test]
async fn a_round_brings_what_changed_and_an_old_cursor_everything() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        let sam = world.put_sam();
        world.read().await;
        assert_eq!(world.shelf.contacts.len(), 2, "{}", world.name);
        world.change_elsewhere(&lena, Elsewhere::Job);
        world.delete_elsewhere(&sam);
        let rounds = world.read().await;
        assert!(!rounds[0].is_full, "{}", world.name);
        assert_eq!(world.card("Lena Fischer").job_title, NEW_JOB);
        assert_eq!(world.shelf.contacts.len(), 1, "{}", world.name);

        let sam = world.put_sam();
        world.read().await;
        world.delete_elsewhere(&sam);
        world.expire_cursors();
        world.read().await;
        assert_eq!(world.shelf.contacts.len(), 1, "{}", world.name);
        // A cursor of nobody's.
        world.cursor = Some(my_mail_provider::contacts::Cursor::from_stored(
            "x".to_owned(),
        ));
        assert!(world.read().await[0].is_full, "{}", world.name);
    }
}

#[tokio::test]
async fn a_change_writes_what_is_wished_and_nothing_else() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        let wish = ContactWish {
            company: Some("Other Ltd".to_owned()),
            nickname: Some("Leni".to_owned()),
            notes: Some(String::new()),
            ..mobile("+49 170 555 0111")
        };
        let saved = done(world.change(&lena, wish.clone()).await.unwrap());
        assert!(saved.is_as_wished, "{}", world.name);
        world.read().await;
        let card = world.card("Lena Fischer");
        assert_eq!(card.with(&wish), *card, "{}", world.name);
        assert_eq!(card.job_title, "Designer");
        assert!(
            world.spouse(&lena),
            "{}: what is not shown is lost",
            world.name
        );
    }
}

#[tokio::test]
async fn another_field_changed_elsewhere_is_not_in_the_way() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        world.change_elsewhere(&lena, Elsewhere::Job);
        // At Google the company and the job are one field.
        let wish = ContactWish {
            company: Some("Other Ltd".to_owned()),
            ..ContactWish::default()
        };
        done(world.change(&lena, wish).await.unwrap());
        let card = world.card("Lena Fischer");
        assert_eq!(card.company, "Other Ltd", "{}", world.name);
        assert_eq!(card.job_title, NEW_JOB, "{}", world.name);
    }
}

#[tokio::test]
async fn the_same_field_changed_elsewhere_is_asked_about() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        world.change_elsewhere(&lena, Elsewhere::Mobile);
        let before = world.writes();
        let wish = mobile("+49 170 555 0111");
        let outcome = world.change(&lena, wish.clone()).await.unwrap();
        let ContactOutcome::ChangedElsewhere { fields, .. } = outcome else {
            panic!("{}: {outcome:?}", world.name);
        };
        assert_eq!(fields, [ContactField::Phones], "{}", world.name);
        assert_eq!(world.card("Lena Fischer").phones[0].number, NEW_MOBILE);
        // At a server of files a write with the old version is what finds out.
        if !world.is_dav() {
            assert_eq!(world.writes(), before, "{}", world.name);
        }
        // "Keep mine".
        let saved = done(world.change(&lena, wish).await.unwrap());
        assert!(saved.is_as_wished, "{}", world.name);
        assert_eq!(
            world.card("Lena Fischer").phones[0].number,
            "+49 170 555 0111"
        );
    }
}

#[tokio::test]
async fn a_lost_answer_is_found_out_and_nothing_is_done_twice() {
    for mishap in [Mishap::LostAnswer, Mishap::Refused] {
        for mut world in World::all().await {
            let lena = world.put_lena();
            world.read().await;
            world.next_write(mishap);
            done(world.act(create(Vec::new())).await.unwrap());
            assert_eq!(world.count(), 2, "{} {mishap:?}", world.name);
            assert_eq!(world.card("Mia Keller").notes, mia().notes);
            world.next_write(mishap);
            let wish = mobile("+49 170 555 0111");
            let saved = done(world.change(&lena, wish).await.unwrap());
            assert!(saved.is_as_wished, "{} {mishap:?}", world.name);
            world.next_write(mishap);
            let outcome = world.act(ContactWork::Delete { id: lena.clone() }).await;
            if mishap == Mishap::LostAnswer {
                world.is_deleted_already(outcome.unwrap(), &lena);
            } else {
                done(outcome.unwrap());
            }
            assert_eq!(world.count(), 1, "{} {mishap:?}", world.name);
            world.read().await;
            assert_eq!(world.shelf.contacts.len(), 1, "{}", world.name);
        }
    }
}

#[tokio::test]
async fn what_somebody_changed_is_not_deleted_unasked() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        world.change_elsewhere(&lena, Elsewhere::Mobile);
        let delete = || ContactWork::Delete { id: lena.clone() };
        let outcome = world.act(delete()).await.unwrap();
        let ContactOutcome::ChangedElsewhere { fields, .. } = outcome else {
            panic!("{}: {outcome:?}", world.name);
        };
        assert_eq!(fields, [ContactField::Phones], "{}", world.name);
        assert_eq!(world.count(), 1, "{}", world.name);
        // Asked, the user wants it all the same.
        done(world.act(delete()).await.unwrap());
        assert_eq!(world.count(), 0, "{}", world.name);
    }
}

#[tokio::test]
async fn what_is_gone_is_said_to_be_gone() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        world.delete_elsewhere(&lena);
        let outcome = world.change(&lena, mobile("1")).await.unwrap();
        assert_eq!(outcome, ContactOutcome::Gone, "{}", world.name);
        let gone = world.client.contact(&world.place, &lena).await.unwrap();
        assert_eq!(gone, ContactNews::Removed(lena.clone()), "{}", world.name);
        let work = ContactWork::Delete { id: lena.clone() };
        let outcome = world.act(work).await.unwrap();
        world.is_deleted_already(outcome, &lena);
    }
}

#[tokio::test]
async fn a_contact_read_by_itself_is_what_the_round_said() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        let read = world.client.contact(&world.place, &lena).await.unwrap();
        let ContactNews::Contact(stored) = read else {
            panic!("{}: {read:?}", world.name);
        };
        let known = world.shelf.record("Lena Fischer");
        assert_eq!(stored.contact, *known, "{}", world.name);
    }
}

#[tokio::test]
async fn people_join_a_group_which_is_renamed_and_deleted_without_them() {
    for mut world in World::all().await {
        world.put_lena();
        let sam = world.put_sam();
        world.read().await;
        let members = vec![world.member("Lena Fischer"), world.member("Sam Weber")];
        let work = ContactWork::CreateGroup {
            key: NewItemKey::random(at(0)),
            name: "Board".to_owned(),
            members: members.clone(),
        };
        world.next_write(Mishap::LostAnswer);
        assert!(done(world.act(work).await.unwrap()).is_as_wished);
        let both = || Some(vec!["Lena Fischer".to_owned(), "Sam Weber".to_owned()]);
        assert_eq!(world.shelf.members("Board"), both(), "{}", world.name);

        let work = ContactWork::ChangeMembers {
            group: world.shelf.key("Board"),
            join: Vec::new(),
            leave: vec![members[1].clone()],
        };
        assert!(done(world.act(work).await.unwrap()).is_as_wished);
        world.read().await;
        let lena = || Some(vec!["Lena Fischer".to_owned()]);
        assert_eq!(world.shelf.members("Board"), lena(), "{}", world.name);

        let rename = |world: &World, from: &str, to: &str| ContactWork::RenameGroup {
            group: world.shelf.key("Board"),
            from: from.to_owned(),
            to: to.to_owned(),
            members: members.clone(),
        };
        let work = rename(&world, "Board", "Council");
        done(world.act(work).await.unwrap());
        world.read().await;
        assert_eq!(world.shelf.members("Council"), lena(), "{}", world.name);
        assert_eq!(world.shelf.members("Board"), None, "{}", world.name);

        let work = ContactWork::DeleteGroup {
            group: world.shelf.key("Council"),
            members: members.clone(),
        };
        world.next_write(Mishap::LostAnswer);
        done(world.act(work).await.unwrap());
        world.read().await;
        assert_eq!(world.shelf.members("Council"), None, "{}", world.name);
        assert_eq!(world.shelf.contacts.len(), 2, "{}", world.name);
        assert!(world.shelf.contacts.contains_key(sam.as_str()));
    }
}

#[tokio::test]
async fn a_new_contact_is_put_into_its_group() {
    for mut world in World::all().await {
        world.put_lena();
        world.read().await;
        let members = vec![world.member("Lena Fischer")];
        let work = ContactWork::CreateGroup {
            key: NewItemKey::random(at(0)),
            name: "Board".to_owned(),
            members,
        };
        done(world.act(work).await.unwrap());
        let work = create(vec![world.shelf.key("Board")]);
        world.next_write(Mishap::LostAnswer);
        assert!(done(world.act(work).await.unwrap()).is_as_wished);
        world.read().await;
        let both = vec!["Lena Fischer".to_owned(), "Mia Keller".to_owned()];
        assert_eq!(world.shelf.members("Board"), Some(both), "{}", world.name);
    }
}

#[tokio::test]
async fn who_is_gone_cannot_join_and_that_is_said() {
    for mut world in World::all().await {
        world.put_lena();
        let sam = world.put_sam();
        world.read().await;
        let lena = world.member("Lena Fischer");
        let gone = world.member("Sam Weber");
        world.delete_elsewhere(&sam);
        let work = ContactWork::CreateGroup {
            key: NewItemKey::random(at(0)),
            name: "Board".to_owned(),
            members: vec![gone, lena],
        };
        let saved = done(world.act(work).await.unwrap());
        // A group that is a card names whomever it is given.
        if !world.is_dav() {
            assert_eq!(saved.missing, [sam], "{}", world.name);
            assert!(!saved.is_as_wished, "{}", world.name);
        }
    }
}

#[tokio::test]
async fn what_makes_no_sense_or_was_not_seen_is_refused_and_nothing_is_sent() {
    for mut world in World::all().await {
        let lena = world.put_lena();
        world.read().await;
        let kept = world.shelf.contact("Lena Fischer").kept.clone();
        let before = world.writes();
        let change = |wish| ContactWork::Change {
            id: lena.clone(),
            wish: Box::new(wish),
        };
        let nobody = ContactWish {
            name: Some(PersonName::default()),
            company: Some(String::new()),
            emails: Some(Vec::new()),
            phones: Some(Vec::new()),
            ..ContactWish::default()
        };
        let other = ContactWork::Delete {
            id: world.put_sam(),
        };
        let empty = ContactWork::Create {
            key: NewItemKey::random(at(0)),
            card: Box::default(),
            groups: Vec::new(),
        };
        let invalid = ContactRefusal::Invalid("a change that changes nothing");
        let bad = Kept::new("{}".to_owned());
        for (work, from, refusal) in [
            (change(nobody), Some(&kept), ContactRefusal::Nobody),
            (change(ContactWish::default()), Some(&kept), invalid),
            (change(mobile("1")), None, ContactRefusal::Kept),
            (change(mobile("1")), Some(&bad), ContactRefusal::Kept),
            (other, Some(&kept), ContactRefusal::Kept),
            (empty, None, ContactRefusal::Nobody),
        ] {
            let error = world.send(&work, from, Attempt::First).await.unwrap_err();
            assert_eq!(error.refusal(), Some(refusal), "{} {work:?}", world.name);
        }
        assert_eq!(world.writes(), before, "{}", world.name);
    }
}

#[tokio::test]
async fn places_say_what_can_be_done_there() {
    for world in World::all().await {
        let list = world.client.places(&[]).await.unwrap();
        assert_eq!(list.unreadable, 0, "{}", world.name);
        let main: Vec<_> = list.places.iter().filter(|place| place.is_main).collect();
        assert_eq!(main.len(), 1, "{}", world.name);
        assert!(main[0].rights.add && main[0].rights.change && main[0].rights.delete);
        assert!(list.places.iter().any(|place| place.id == world.place));
        let groups = world.client.abilities().groups;
        assert_ne!(groups, ContactGroups::None);
    }
}

#[tokio::test]
async fn the_directory_is_an_ability_and_its_permission_is_asked_for() {
    for world in World::all().await {
        if let Fake::Microsoft(fake) = &world.fake {
            let refused = graph::error(403, "Authorization_RequestDenied");
            fake.mailbox().fail("/users", 1, refused);
        }
        if let Fake::Google(fake) = &world.fake {
            fake.grant(&["https://www.googleapis.com/auth/contacts"]);
        }
        let found = world.client.search_directory("lena").await;
        let kind = found.map_err(|error| error.kind()).unwrap_err();
        let expected = if world.client.abilities().directory {
            ErrorKind::PermissionMissing
        } else {
            ErrorKind::Unsupported
        };
        assert_eq!(kind, expected, "{}", world.name);
        let error = world.client.search_directory(" ").await.unwrap_err();
        assert!(error.refusal().is_some(), "{}", world.name);
    }
}
