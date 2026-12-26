//! Whom to write to out of the contacts, and groups among the recipients, over a real store.

use my_mail_model::{
    ContactCard, ContactEmail, ContactLabel, ContactNews, ContactPlaceRecord, ContactRecord,
    ContactRights, EmailAddress, GroupKey, Kept, StoredContact, Timestamp,
};

use super::super::*;
use super::support::{Bench, person};

const TEAM: &str = "Platform team";

const NAMES: [(&str, &[&str]); 9] = [
    ("Sam A", &["a@example.com"]),
    ("Sam B", &["b@example.com"]),
    ("Sam C", &["c@example.com"]),
    ("Sam D", &["d@example.com"]),
    ("Sam E", &["e@example.com"]),
    ("Sam F", &["f@example.com"]),
    ("Sam G", &["g@example.com"]),
    ("Sam H", &["h@example.com"]),
    ("Sam I", &["i@example.com"]),
];

/// Somebody in the contacts: the name, the addresses, whether they are a favourite, and whether they are in [`TEAM`].
struct Somebody {
    name: &'static str,
    addresses: &'static [&'static str],
    is_favourite: bool,
    is_in_team: bool,
}

const fn somebody(name: &'static str, addresses: &'static [&'static str]) -> Somebody {
    Somebody {
        name,
        addresses,
        is_favourite: false,
        is_in_team: false,
    }
}

const fn in_team(name: &'static str, addresses: &'static [&'static str]) -> Somebody {
    Somebody {
        is_in_team: true,
        ..somebody(name, addresses)
    }
}

/// Puts them into the contacts of the first account; whoever has the name already is changed.
async fn know(bench: &Bench, people: &[Somebody]) {
    let store = &bench.store;
    let main = ContactPlaceRecord {
        id: "main".parse().unwrap(),
        name: "Contacts".to_owned(),
        is_main: true,
        rights: ContactRights {
            add: true,
            change: true,
            delete: true,
        },
    };
    let at = Timestamp::from_unix_millis;
    let put = store.put_contact_places(bench.account(), vec![main], 0, at(1));
    put.await.unwrap();
    let place = store.contact_places().await.unwrap()[0].id;
    let email = |address: &&str| ContactEmail {
        address: (*address).to_owned(),
        label: ContactLabel::Other,
        is_preferred: false,
    };
    let news = people.iter().map(|one| {
        let team = one.is_in_team.then(|| GroupKey::Name(TEAM.to_owned()));
        ContactNews::Contact(Box::new(StoredContact {
            contact: ContactRecord {
                id: one.name.replace(' ', "-").parse().unwrap(),
                uid: None,
                shown_name: one.name.to_owned(),
                card: ContactCard {
                    emails: one.addresses.iter().map(email).collect(),
                    ..ContactCard::default()
                },
                groups: team.into_iter().collect(),
                is_favourite: one.is_favourite,
                in_part: Vec::new(),
                more: Vec::new(),
                written_at: None,
            },
            kept: Kept::new(format!("{} {}", one.name, one.is_in_team)),
        }))
    });
    let page = my_mail_store::ContactPage {
        news: news.collect(),
        cursor: "next".to_owned(),
        is_full: false,
        begins: false,
        unnamed: 0,
        has_more: false,
        stuck: Vec::new(),
    };
    let applied = store.apply_contact_page(place, page, at(2));
    assert!(applied.await.unwrap());
}

async fn suggested(bench: &mut Bench, compose: ComposeId, text: &str) -> Whom {
    bench.send(WritingCommand::Suggest {
        compose,
        field: Field::To,
        text: text.to_owned(),
    });
    let text = text.to_owned();
    bench
        .find(|event| match event {
            WritingEvent::Suggestions {
                text: asked, whom, ..
            } if *asked == text => Some(whom.clone()),
            _ => None,
        })
        .await
}

/// Each as its address, a group as its name and how many are in it.
fn shown(whom: &Whom) -> Vec<String> {
    let one = |one: &Candidate| match one {
        Candidate::Person(one) => one.person.address().to_string(),
        Candidate::Group(one) => {
            format!("{} {}", one.group.name().as_str(), one.group.people().len())
        }
    };
    whom.candidates.iter().map(one).collect()
}

fn group_of(whom: &Whom) -> RecipientGroup {
    let mut groups = whom.candidates.iter().filter_map(|one| match one {
        Candidate::Group(one) => Some(one.group.clone()),
        Candidate::Person(_) => None,
    });
    groups.next().expect("a group is suggested")
}

fn address(text: &str) -> EmailAddress {
    text.parse().unwrap()
}

#[tokio::test]
async fn contacts_come_before_people_from_mail_and_nobody_twice() {
    let mut bench = Bench::new().await;
    // Priya wrote, and so did somebody who is in no contacts.
    bench.received("r", "<p>x</p>", &[], |_| {}).await;
    know(
        &bench,
        &[
            somebody("Priya Raman", &["PRIYA@example.com", "pr@example.org"]),
            somebody("Prisca Holm", &["prisca@example.com"]),
            Somebody {
                is_favourite: true,
                ..somebody("Zoe Price", &["zoe@example.com"])
            },
            somebody("Primo", &[]),
            in_team("Ann", &["ann@example.com"]),
            in_team("Ben", &["ben@example.com"]),
            in_team("Without Mail", &[]),
        ],
    )
    .await;
    let compose = bench.open_new().await;
    let whom = suggested(&mut bench, compose, "pri").await;
    assert_eq!(
        shown(&whom),
        [
            "zoe@example.com",
            "prisca@example.com",
            "PRIYA@example.com",
            "pr@example.org"
        ],
        "a favourite, then by name, then the further addresses; who has no address isn't there"
    );
    let priya = whom.people().nth(2).unwrap();
    assert_eq!(
        (&priya.name_marks, &priya.address_marks),
        (&vec![(0, 3)], &vec![(0, 3)])
    );
    // The address that was typed is the one that is offered first.
    let whom = suggested(&mut bench, compose, "pr@").await;
    assert_eq!(shown(&whom)[0], "pr@example.org");
    // A group with those whom mail reaches.
    let whom = suggested(&mut bench, compose, "plat").await;
    assert_eq!(shown(&whom), ["Platform team 2"]);
    let Candidate::Group(team) = &whom.candidates[0] else {
        panic!("{whom:?}");
    };
    assert_eq!(
        (team.account, &team.name_marks),
        (bench.account(), &vec![(0, 4)])
    );
    assert!(!format!("{whom:?}").contains("Platform"));
    // Whoever gets it already isn't offered, nor their other addresses before the others.
    bench.address(compose, "priya@example.com");
    let whom = suggested(&mut bench, compose, "pri").await;
    assert_eq!(
        shown(&whom),
        ["zoe@example.com", "prisca@example.com", "pr@example.org"]
    );
    assert_eq!(suggested(&mut bench, compose, " ").await, Whom::default());
    bench.stop().await;
}

/// The one written to stands before the other contacts, and who is in no contacts after them.
#[tokio::test]
async fn habits_order_the_contacts() {
    let mut bench = Bench::new().await;
    know(
        &bench,
        &[
            somebody("Pria Alm", &["alm@example.com"]),
            somebody("Pria Berg", &["berg@example.com"]),
        ],
    )
    .await;
    bench
        .received("mine", "<p>x</p>", &[], |message| {
            message.to = vec![
                person("Pria Berg", "berg@example.com"),
                person("Prisca Post", "post@example.com"),
            ];
        })
        .await;
    // The user wrote it.
    bench.execute("UPDATE folders SET role = 'sent_items' WHERE role = 'inbox'");
    let compose = bench.open_new().await;
    let whom = suggested(&mut bench, compose, "pri").await;
    assert_eq!(
        shown(&whom),
        ["berg@example.com", "alm@example.com", "post@example.com"]
    );
    bench.stop().await;
}

#[tokio::test]
async fn there_are_at_most_six_whoever_is_there_already() {
    let mut bench = Bench::new().await;
    let people = NAMES.map(|(name, addresses)| somebody(name, addresses));
    know(&bench, &people).await;
    let compose = bench.open_new().await;
    let whom = suggested(&mut bench, compose, "sam").await;
    assert_eq!(whom.candidates.len(), 6);
    bench.address(compose, "a@example.com, b@example.com, c@example.com");
    let whom = suggested(&mut bench, compose, "sam").await;
    assert_eq!(
        shown(&whom),
        ["d", "e", "f", "g", "h", "i"].map(|name| format!("{name}@example.com"))
    );
    bench.stop().await;
}

/// A group is one entry until it is sent, and goes to those who are in it then, but for whoever was left out.
#[tokio::test]
async fn a_group_goes_to_those_who_are_in_it_when_it_is_sent() {
    let mut bench = Bench::new().await;
    know(
        &bench,
        &[
            in_team("Ann", &["ann@example.com"]),
            in_team("Ben", &["ben@example.com"]),
            somebody("Cem", &["cem@example.com"]),
        ],
    )
    .await;
    let compose = bench.open_new().await;
    let group = group_of(&suggested(&mut bench, compose, "plat").await);
    let add = |field| WritingCommand::AddGroup {
        compose,
        field,
        group: group.clone(),
    };
    bench.send(add(Field::To));
    bench.send(add(Field::To));
    let state = bench.state(compose, |state| !state.to.is_empty()).await;
    assert_eq!(
        (state.to.entries().len(), state.to.recipients().count()),
        (1, 2)
    );
    // It is there, and so is everybody in it.
    assert_eq!(suggested(&mut bench, compose, "plat").await.candidates, []);
    assert_eq!(suggested(&mut bench, compose, "ann").await.candidates, []);

    let leave = |left_out: &[&str]| WritingCommand::LeaveOut {
        compose,
        field: Field::To,
        group: group.id(),
        left_out: left_out.iter().map(|one| address(one)).collect(),
    };
    // Nobody would be left: that changes nothing.
    bench.send(leave(&["ann@example.com", "ben@example.com"]));
    bench.send(leave(&["ben@example.com"]));
    let state = bench
        .state(compose, |state| state.to.recipients().count() == 1)
        .await;
    assert_eq!(state.to.groups().next().unwrap().1.left_out().len(), 1);

    // Ann is gone from it and Cem joined; Ben stays left out.
    know(
        &bench,
        &[
            somebody("Ann", &["ann@example.com"]),
            in_team("Cem", &["cem@example.com"]),
        ],
    )
    .await;
    bench.subject(compose, "Plan");
    bench.write(compose, "hello");
    let draft = bench.sends(compose).await;
    bench
        .notice(|notice| *notice == Notice::Sent { draft })
        .await;
    let sent = bench.graph.sent();
    assert_eq!(
        (sent.len(), sent[0].to.clone()),
        (1, vec!["cem@example.com".to_owned()])
    );
    bench.stop().await;
}

/// Closed and opened again it is the group still, with those who are in it now; one that is gone keeps the people it had.
#[tokio::test]
async fn a_draft_keeps_its_groups() {
    let mut bench = Bench::new().await;
    know(
        &bench,
        &[
            in_team("Ann", &["ann@example.com"]),
            in_team("Ben", &["ben@example.com"]),
        ],
    )
    .await;
    let compose = bench.open_new().await;
    let group = group_of(&suggested(&mut bench, compose, "plat").await);
    bench.send(WritingCommand::AddGroup {
        compose,
        field: Field::Bcc,
        group,
    });
    bench.write(compose, "hello");
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    let Closed::Kept {
        draft: Some(draft), ..
    } = bench.closed(compose).await
    else {
        panic!("it is a draft");
    };
    know(&bench, &[in_team("Cem", &["cem@example.com"])]).await;
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    let state = bench.state(compose, |_| true).await;
    let people = |list: &RecipientList| -> Vec<String> {
        let all = list.recipients().map(|one| one.address().to_string());
        all.collect()
    };
    assert_eq!(state.bcc.groups().count(), 1);
    assert_eq!(
        people(&state.bcc),
        ["ann@example.com", "ben@example.com", "cem@example.com"]
    );
    bench.write(compose, "hello again");
    bench.send(WritingCommand::Close {
        compose,
        lose: false,
    });
    bench.closed(compose).await;
    // Nobody is in it any more: it is gone.
    know(
        &bench,
        &[
            somebody("Ann", &["ann@example.com"]),
            somebody("Ben", &["ben@example.com"]),
            somebody("Cem", &["cem@example.com"]),
        ],
    )
    .await;
    assert_eq!(bench.store.contact_groups().await.unwrap(), []);
    let (compose, _) = bench.open(Start::Draft(draft)).await;
    let state = bench.state(compose, |_| true).await;
    assert_eq!(people(&state.bcc).len(), 3);
    bench.stop().await;
}

/// Outside of a mail: the same people and groups, without those who are there.
#[tokio::test]
async fn guests_come_out_of_the_contacts_too() {
    let mut bench = Bench::new().await;
    know(
        &bench,
        &[
            in_team("Ann Plate", &["ann@example.com"]),
            in_team("Ben", &["ben@example.com"]),
        ],
    )
    .await;
    let mut request = 0;
    let mut found = async |there: &[&str]| {
        request += 1;
        let asked = request;
        bench.send(WritingCommand::FindPeople {
            request,
            text: "plat".to_owned(),
            there: there.iter().map(|one| address(one)).collect(),
        });
        let whom = bench.find(|event| match event {
            WritingEvent::PeopleFound { request, whom } if *request == asked => Some(whom.clone()),
            _ => None,
        });
        shown(&whom.await)
    };
    assert_eq!(found(&[]).await, ["ann@example.com", "Platform team 2"]);
    assert_eq!(found(&["ann@example.com"]).await, ["Platform team 2"]);
    // Everybody in it is there.
    let nobody: [&str; 0] = [];
    assert_eq!(found(&["ann@example.com", "ben@example.com"]).await, nobody);
    bench.stop().await;
}
