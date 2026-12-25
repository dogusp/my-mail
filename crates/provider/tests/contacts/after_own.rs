//! A change that waited behind another one of the user's own: it is compared with what they saw, and what the earlier one wrote itself is not
//! in its way.

use my_mail_dav::fake::Manner;
use my_mail_model::{
    Birthday, ContactDay, ContactEmail, ContactField, ContactLabel, ContactNews, ContactOutcome,
    ContactPage, ContactPostal, ContactWish, ContactWork, Kept, PersonName, RemoteId, Seen,
};
use my_mail_provider::contacts::{Attempt, ContactRefusal};
use serde_json::json;

use crate::mobile;
use crate::world::{Elsewhere, Fake, NEW_JOB, World, done};

fn named(given: &str) -> ContactWish {
    ContactWish {
        name: Some(PersonName {
            given: given.to_owned(),
            family: "Vogel".to_owned(),
            ..PersonName::default()
        }),
        ..ContactWish::default()
    }
}

/// Every field, in words each of the three can keep.
fn everything(number: u8) -> ContactWish {
    let text = |what: &str| Some(format!("{what} {number}"));
    ContactWish {
        nickname: text("Nick"),
        company: text("Company"),
        department: text("Department"),
        job_title: text("Job"),
        emails: Some(vec![ContactEmail {
            address: format!("lena-{number}@example.com"),
            label: ContactLabel::Other,
            is_preferred: false,
        }]),
        addresses: Some(vec![ContactPostal {
            po_box: String::new(),
            extended: String::new(),
            street: format!("{number} Main Street"),
            city: "Hamburg".to_owned(),
            region: String::new(),
            code: "20095".to_owned(),
            country: "Germany".to_owned(),
            label: ContactLabel::Work,
        }]),
        pages: Some(vec![ContactPage {
            address: format!("https://www.example.com/{number}"),
            label: ContactLabel::Work,
        }]),
        birthday: Some(ContactDay::Day(
            Birthday::new(Some(1990), 5, 1 + number).unwrap(),
        )),
        notes: text("Note"),
        phones: mobile(&format!("+49 170 555 01{number:02}")).phones,
        ..named(&format!("Lena{number}"))
    }
}

fn kept_in(outcome: ContactOutcome) -> Kept {
    let news = done(outcome).news.into_iter();
    let mut kept = news.filter_map(|news| match news {
        ContactNews::Contact(stored) => Some(stored.kept),
        _ => None,
    });
    kept.next().unwrap()
}

/// Makes the change, and says what the store then has for the next: what the user saw, and what was written since.
async fn wrote(world: &World, id: &RemoteId, seen: &mut Seen<ContactField>, wish: ContactWish) {
    let fields = wish.fields();
    let work = ContactWork::Change {
        id: id.clone(),
        wish: Box::new(wish),
    };
    let from = seen.to_kept().unwrap();
    let outcome = world.send(&work, Some(&from), Attempt::First).await;
    seen.wrote(&kept_in(outcome.unwrap()), &fields);
}

async fn try_to(
    world: &World,
    id: &RemoteId,
    seen: &Seen<ContactField>,
    wish: Option<ContactWish>,
) -> ContactOutcome {
    let id = id.clone();
    let work = match wish.map(Box::new) {
        Some(wish) => ContactWork::Change { id, wish },
        None => ContactWork::Delete { id },
    };
    let from = seen.to_kept().unwrap();
    let outcome = world.send(&work, Some(&from), Attempt::First).await;
    outcome.unwrap_or_else(|error| panic!("{}: {error:?}", world.name))
}

fn in_the_way(world: &World, outcome: ContactOutcome) -> Vec<ContactField> {
    match outcome {
        ContactOutcome::ChangedElsewhere { fields, .. } => fields,
        other => panic!("{}: {other:?}", world.name),
    }
}

async fn worlds() -> Vec<World> {
    let mut all = World::all().await;
    let manner = Manner {
        adds: true,
        ..Manner::default()
    };
    all.push(World::dav("a server that adds to what it is given", manner).await);
    all
}

async fn lena(world: &mut World) -> (RemoteId, Seen<ContactField>) {
    let id = world.put_lena();
    world.read().await;
    let kept = world.shelf.contact("Lena Fischer").kept.clone();
    (id, Seen::new(kept))
}

#[tokio::test]
async fn ones_own_is_never_in_the_way() {
    for later in [None, Some(everything(3))] {
        for first in [
            named("Lina"),
            ContactWish {
                company: Some("Other Ltd".to_owned()),
                ..ContactWish::default()
            },
            everything(1),
        ] {
            for mut world in worlds().await {
                let (id, mut seen) = lena(&mut world).await;
                wrote(&world, &id, &mut seen, first.clone()).await;
                wrote(&world, &id, &mut seen, named("Luna")).await;
                let outcome = try_to(&world, &id, &seen, later.clone()).await;
                assert!(
                    matches!(outcome, ContactOutcome::Done(_)),
                    "{}: {first:?} {later:?}",
                    world.name
                );
                let saved = done(outcome);
                assert!(saved.is_as_wished, "{} {first:?}", world.name);
                assert_eq!(world.count(), usize::from(later.is_some()));
            }
        }
    }
}

#[tokio::test]
async fn what_others_wrote_before_the_first_was_done_is_asked_about() {
    for what in [Elsewhere::Job, Elsewhere::Mobile] {
        let (field, wish) = match what {
            Elsewhere::Job => (
                ContactField::JobTitle,
                ContactWish {
                    job_title: Some("Painter".to_owned()),
                    ..ContactWish::default()
                },
            ),
            Elsewhere::Mobile => (ContactField::Phones, mobile("+49 170 555 0111")),
        };
        // The company and the job are one field at Google.
        let company = ContactWish {
            company: Some("Other Ltd".to_owned()),
            ..ContactWish::default()
        };
        for first in [named("Lina"), company] {
            for mut world in worlds().await {
                let (id, mut seen) = lena(&mut world).await;
                world.change_elsewhere(&id, what);
                wrote(&world, &id, &mut seen, first.clone()).await;
                let outcome = try_to(&world, &id, &seen, None).await;
                let fields = in_the_way(&world, outcome);
                assert!(fields.contains(&field), "{} {fields:?}", world.name);
                let outcome = try_to(&world, &id, &seen, Some(wish.clone())).await;
                assert_eq!(in_the_way(&world, outcome), [field], "{}", world.name);
                let note = ContactWish {
                    notes: Some("Likes tea".to_owned()),
                    ..ContactWish::default()
                };
                done(try_to(&world, &id, &seen, Some(note)).await);
                assert_eq!(world.count(), 1);
            }
        }
    }
}

/// My-mail doesn't show it, and still it is somebody's.
#[tokio::test]
async fn what_is_not_shown_is_not_deleted_unseen_either() {
    for mut world in worlds().await {
        let (id, mut seen) = lena(&mut world).await;
        match &world.fake {
            // The client does not know whom somebody at Microsoft is married to.
            Fake::Microsoft(_) => continue,
            Fake::Google(fake) => {
                let spouse = json!({"relations": [{"person": "Tim", "type": "spouse"}]});
                fake.put_person(id.as_str(), &spouse);
            }
            Fake::Dav(fake) => {
                let text = fake.text("people", "lena.vcf").unwrap();
                fake.put(
                    "people",
                    "lena.vcf",
                    text.replace("SPOUSE:Tom", "SPOUSE:Tim"),
                );
            }
        }
        wrote(&world, &id, &mut seen, named("Lina")).await;
        let outcome = try_to(&world, &id, &seen, None).await;
        assert_eq!(in_the_way(&world, outcome), [], "{}", world.name);
    }
}

#[tokio::test]
async fn a_field_the_user_never_saw_is_asked_about() {
    for mut world in worlds().await {
        let (id, mut seen) = lena(&mut world).await;
        world.change_elsewhere(&id, Elsewhere::Job);
        world.read().await;
        seen.first = world.shelf.contact("Lena Fischer").kept.clone();
        seen.unseen = vec![ContactField::JobTitle];
        let job = |job: &str| ContactWish {
            job_title: Some(job.to_owned()),
            ..ContactWish::default()
        };
        for wish in [None, Some(job("Painter"))] {
            let outcome = try_to(&world, &id, &seen, wish).await;
            assert_eq!(in_the_way(&world, outcome), [ContactField::JobTitle]);
        }
        done(try_to(&world, &id, &seen, Some(job(NEW_JOB))).await);
        wrote(&world, &id, &mut seen, mobile("+49 170 555 0111")).await;
        wrote(&world, &id, &mut seen, job(NEW_JOB)).await;
        assert_eq!(seen.unseen, []);
        done(try_to(&world, &id, &seen, None).await);
        seen.unseen = ContactField::ALL.to_vec();
        // It is gone, so there is nothing to ask about.
        world.is_deleted_already(try_to(&world, &id, &seen, None).await, &id);
        let outcome = try_to(&world, &id, &seen, Some(named("Lina"))).await;
        assert!(matches!(outcome, ContactOutcome::Gone), "{outcome:?}");
    }
}

/// Which groups somebody is in says nothing about whether they are wanted.
#[tokio::test]
async fn a_group_is_not_in_the_way_of_a_deletion() {
    let mut world = World::dav("a server", Manner::default()).await;
    let (id, seen) = lena(&mut world).await;
    let Fake::Dav(fake) = &world.fake else {
        panic!("a CardDAV server")
    };
    let text = fake.text("people", "lena.vcf").unwrap();
    let text = text.replace("END:VCARD", "CATEGORIES:Friends\r\nEND:VCARD");
    fake.put("people", "lena.vcf", text);
    done(try_to(&world, &id, &seen, None).await);
    assert_eq!(world.count(), 0);
}

#[tokio::test]
async fn words_of_a_newer_version_are_refused() {
    for mut world in worlds().await {
        let (id, _) = lena(&mut world).await;
        let newer = "{\"form\":2,\"what\":\"seen\",\"value\":{}}".to_owned();
        let work = ContactWork::Delete { id };
        let newer = Kept::new(newer);
        let answer = world.send(&work, Some(&newer), Attempt::First).await;
        assert_eq!(answer.unwrap_err().refusal(), Some(ContactRefusal::Kept));
        assert_eq!(world.count(), 1);
    }
}
